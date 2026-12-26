// Measures the connection over a simulated link, with each performance setting on and off.
// Needs a container of its own with tc and NET_ADMIN: the link is made on its loopback device.
// usage: node link.mjs <directory with the binaries> [rounds [first settings,second settings...]]
//        node link.mjs <directory with the binaries> --recovery [latency|balanced|quality]
import { execFileSync } from 'node:child_process';
import { existsSync } from 'node:fs';
import { agentLog, assert, begin, cli, connected, keyLatencies, latencyStats, leave, marker, pair, run, sees, sleep, type } from './harness.mjs';

assert(existsSync('/.dockerenv'), 'only in a container');
const recovery = process.argv[3] === '--recovery';
const rounds = Number(process.argv[3] ?? 25);
const wanted = process.argv[4];
process.argv.length = 3;
// 20 ms each way, so 40 ms there and back; the buffer holds what the link carries in 60 ms.
const LINK = ['delay', '20ms', 'loss', '1%', 'rate', '5mbit', 'limit', '64'];
const tc = (...args) => execFileSync('tc', args, { encoding: 'utf8' });
/// Packets that the simulated link has dropped so far, by chance or for want of room.
const dropped = () => Number(tc('-s', 'qdisc', 'show', 'dev', 'lo').match(/dropped (\d+)/)?.[1] ?? 0);

if (recovery && process.env.UNIFI_REMOTE_LOG !== 'trace') process.env.UNIFI_REMOTE_LOG = 'debug';
await begin(['--helper', '/nonexistent', '--console-command', 'bash', '--norc', '--noprofile', '-i']);
await pair();

// Seeded text fills the screen below the marker. The same loop reads keys while drawing.
const flood = [
  "stty -echo; printf '\\e[?25l\\e[2J\\e[H\\e[42m    \\e[0m'",
  'read -r rows columns < <(stty size)',
  "noise=$(awk 'BEGIN { srand(417); for (i=0; i<8192; i++) printf \"%c\", 33+int(rand()*94) }')",
  "for ((phase=0; ; phase++)); do picture=$'\\e[2;1H'",
  'for ((row=2; row<rows; row++)); do start=$(((row*127+phase*79)%7800)); picture+="${noise:start:columns-1}"$\'\\r\\n\'; done',
  "printf '%s' \"$picture\"",
  'if read -rsn1 -t .025 key; then case $key in ' +
    "1) printf '\\e]52;c;cmVjb3ZlcnktaW5wdXQ=\\a';; " +
    "2) printf '\\e[1;1H\\e[45m    \\e[0m';; esac; fi; done",
].join('; ') + '\n';

function probe(page, channel) {
  return page.evaluate(async channel => {
    const from = viewer.log.length;
    const began = performance.now();
    if (channel === 'control') {
      viewer.send('control', { type: 'ctrlAltDel' });
      await viewer.until(message => message.type === 'ctrlAltDelResult' && message.outcome === 'unavailable', 2, from);
    } else {
      viewer.press('Digit1');
      await viewer.until(message => message.type === 'clipboardText' && message.text === 'recovery-input', 2, from);
    }
    return performance.now() - began;
  }, channel);
}

async function recover(priority) {
  assert(['balanced', 'latency', 'quality'].includes(priority), 'unknown streaming priority');
  await cli(['tune', '--priority', priority]);
  const shape = (verb, rate, limit) => tc('qdisc', verb, 'dev', 'lo', 'root', 'netem',
    'delay', '20ms', 'rate', rate, 'limit', String(limit));
  // Allow a full initial frame through in every mode, including an unpaced
  // sender. Loss before the test would make it back off before the drop.
  shape('add', '20mbit', 512);
  try {
    const page = await connected();
    await type(page, flood);
    await sees(page, [108, 191, 95], { x: 0.002, y: 0.004 });
    const stats = () => page.evaluate(() => viewer.stats());
    const warm = await stats();
    // A full console of text can take longer than half a second at the initial bitrate.
    let before = warm;
    for (let i = 0; i < 32 && before.frames < warm.frames + 2; i++) {
      await sleep(100);
      before = await stats();
    }
    assert(before.frames >= warm.frames + 2, `no continuous redraw before the capacity drop (${warm.frames} to ${before.frames})`);

    const baseline = await Promise.all([probe(page, 'control'), probe(page, 'input')]);
    const began = performance.now();
    const from = agentLog.length;
    const firstDropped = dropped();
    shape('change', '1800kbit', 48);
    await sleep(1600);
    const [input, control] = await Promise.all([probe(page, 'input'), probe(page, 'control'), sleep(2000)]);
    const lostOnLink = dropped() - firstDropped;
    const restore = performance.now();
    shape('change', '20mbit', 512);
    const latest = await page.evaluate(() => viewer.latency(() => viewer.press('Digit2'), [192, 121, 219], 8));
    const visible = performance.now();
    const after = await stats();
    const lines = agentLog.slice(from);
    const rates = await page.evaluate(() => viewer.log.filter(m => m.type === 'videoTarget').map(m => m.bitrate));
    console.log('target bitrate', rates.slice(-9).join(' '));
    const count = phrase => lines.filter(line => line.includes(phrase)).length;
    const resets = count('video recovery: reset');
    const requests = count('video recovery: keyframe requested');
    const replacements = count('video recovery: keyframe received');
    const keyframes = after.keyframes - before.keyframes;
    const pli = after.pli - before.pli;
    const nack = after.nack - before.nack;
    const lost = after.lost - before.lost;
    const bound = Math.ceil((performance.now() - began) / 500) + 1;

    console.log(`recovery ${priority}: baseline ${baseline.map(n => n.toFixed(0))} ms, restore to newest picture ${(visible - restore).toFixed(1)} ms, key to picture ${latest.total.toFixed(1)} ms, input ${input.toFixed(1)} ms, control ${control.toFixed(1)} ms, link drops ${lostOnLink}, video lost ${lost}, PLI ${pli}, NACK ${nack}, decoded keyframes ${keyframes}, sender resets ${resets}, replacements ${replacements}, requests ${requests}/${bound}`);
    assert(rates.some(bitrate => bitrate < rates[0]), 'the sender did not reduce the video target');
    assert(lostOnLink > 0 && (pli > 0 || nack > 0 || lost > 0), 'the simulated bottleneck did not cause video loss');
    assert(resets > 0, 'the sender did not reset the dependent frames');
    assert(keyframes > 0, 'the viewer did not decode a recovery keyframe');
    // A bitrate change can supply a keyframe before the sender needs to ask for one.
    assert(replacements > 0, 'the sender did not replace the broken chain');
    assert(requests <= bound, 'the sender flooded the source with keyframe requests');
    assert(input < 2000 && control < 2000, 'input/control delayed by more than 2 s');
    assert(Number.isFinite(latest.total), 'the newest picture did not arrive');
    await leave(page);
  } finally {
    tc('qdisc', 'del', 'dev', 'lo', 'root');
  }
}

if (recovery) await run({ 'link --recovery': () => recover(wanted ?? 'latency') });

function show(list) {
  const { median, p95 } = latencyStats(list);
  return `${median.toFixed(0)} / ${p95.toFixed(0)}`;
}

async function measure(name, settings) {
  const switches = ['pacing', 'playout-delay', 'arrival-estimate'];
  await cli(['tune', ...switches.flatMap(name => [`--${name}`, settings.includes(name) ? 'on' : 'off'])]);
  const page = await connected();
  // Each new screen of text changes the same corner as the single keys below.
  await type(page, `s() { t=$(head -c 4000 /dev/urandom | base64 -w 127 | head -34); clear; printf '\\e[4%sm  \\e[0m%s' "$1" "$t"; }\n`);
  await sleep(1500);
  const before = dropped();
  const screens = [];
  for (let i = 0; i < rounds; i++) {
    const result = await page.evaluate(([digit, rgb]) => viewer.latency(() => viewer.type(`s ${digit}\n`), rgb), marker(i));
    screens.push(result.total);
    await sleep(400);
  }
  const after = dropped();
  const keys = (await keyLatencies(page, rounds * 2, 150)).map(r => r.total);
  // Text without end for twenty seconds: what rate is found, and how much is lost on the way.
  await type(page, 'while :; do head -c 30000 /dev/urandom | base64 -w 127; done\n');
  await sleep(2000);
  const start = await page.evaluate(() => viewer.stats());
  const startDropped = dropped();
  await sleep(20000);
  const end = await page.evaluate(() => viewer.stats());
  const endDropped = dropped();
  const rates = await page.evaluate(() => viewer.log.filter(m => m.type === 'videoTarget').map(m => m.bitrate));
  await page.evaluate(() => viewer.press('ControlLeft', 'KeyC'));
  await leave(page);
  console.log(`| ${name} | ${show(screens)} | ${show(keys)} | ${after - before} | ${((end.frames - start.frames) / 20).toFixed(1)} | ${((end.bytes - start.bytes) * 8 / 20e6).toFixed(2)} | ${endDropped - startDropped} | ${(end.jitter * 1000).toFixed(0)} | ${rates.map(r => (r / 1e6).toFixed(1)).slice(-6).join(' ')} |`);
}

console.log('| Settings | full screen, ms (median / 95%) | key, ms (median / 95%) | packets dropped in full screens | flood, frames/s | flood, Mb/s | packets dropped in flood | browser buffer, ms | last targets, Mb/s |');
console.log('|---|---|---|---|---|---|---|---|---|');
if (!wanted) await measure('no simulated link, defaults', []);
tc('qdisc', 'add', 'dev', 'lo', 'root', 'netem', ...LINK);
const chosen = wanted?.split(',').map(name => [name, name.split('+').filter(part => part !== 'off')]);
for (const [name, settings] of chosen ?? [
  ['defaults', []],
  ['pacing', ['pacing']],
  ['playout delay', ['playout-delay']],
  ['arrival estimate', ['arrival-estimate']],
  ['pacing and playout delay', ['pacing', 'playout-delay']],
  ['all three', ['pacing', 'playout-delay', 'arrival-estimate']],
  ['defaults, again', []],
]) await measure(name, settings);
process.exit(0);
