// Measures the connection over a simulated link, with each performance setting on and off.
// Needs a container of its own with tc and NET_ADMIN: the link is made on its loopback device.
// usage: node link.mjs <directory with the binaries> [rounds [first settings,second settings...]]
import { execFileSync } from 'node:child_process';
import { existsSync } from 'node:fs';
import { assert, begin, cli, connected, keyLatencies, latencyStats, leave, marker, pair, sleep, type } from './harness.mjs';

assert(existsSync('/.dockerenv'), 'only in a container');
const rounds = Number(process.argv[3] ?? 25);
const wanted = process.argv[4];
process.argv.length = 3;
// 20 ms each way, so 40 ms there and back; the buffer holds what the link carries in 60 ms.
const LINK = ['delay', '20ms', 'loss', '1%', 'rate', '5mbit', 'limit', '64'];
const tc = (...args) => execFileSync('tc', args, { encoding: 'utf8' });
/// Packets that the simulated link has dropped so far, by chance or for want of room.
const dropped = () => Number(tc('-s', 'qdisc', 'show', 'dev', 'lo').match(/dropped (\d+)/)?.[1] ?? 0);

await begin(['--helper', '/nonexistent', '--console-command', 'bash', '--norc', '--noprofile', '-i']);
await pair();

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
if (!wanted) await measure('no simulated link, all off', []);
tc('qdisc', 'add', 'dev', 'lo', 'root', 'netem', ...LINK);
const chosen = wanted?.split(',').map(name => [name, name.split('+').filter(part => part !== 'off')]);
for (const [name, settings] of chosen ?? [
  ['all off', []],
  ['pacing', ['pacing']],
  ['playout delay', ['playout-delay']],
  ['arrival estimate', ['arrival-estimate']],
  ['pacing and playout delay', ['pacing', 'playout-delay']],
  ['all three', ['pacing', 'playout-delay', 'arrival-estimate']],
  ['all off, again', []],
]) await measure(name, settings);
process.exit(0);
