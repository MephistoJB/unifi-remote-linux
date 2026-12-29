import QtQuick
import Quickshell.Io

// Follows the status of one control socket (docs/control.md) and sends requests to it.
Item {
  id: root

  property string path: ""
  // The last status, or null while the service does not answer.
  property var status: null
  signal failed(string message)

  visible: false

  function ask(request) {
    one.createObject(root, { request: JSON.stringify(request) + "\n" })
  }

  Socket {
    id: feed
    path: root.path
    connected: root.path !== ""
    onConnectedChanged: {
      if (connected) {
        write('{"command":"watch"}\n')
        flush()
      } else {
        root.status = null
      }
    }
    parser: SplitParser {
      onRead: line => {
        try {
          const answer = JSON.parse(line)
          root.status = answer.ok ? answer.status : null
        } catch (error) {
          root.status = null
        }
      }
    }
  }

  // The socket for sign-ins is there only while someone is signed in.
  Timer {
    interval: 5000
    repeat: true
    running: root.status === null && root.path !== ""
    onTriggered: {
      feed.connected = false
      feed.connected = true
    }
  }

  // A watching connection takes no requests, so each has its own.
  Component {
    id: one
    Socket {
      id: socket
      property string request: ""
      property bool done: false
      function finish(message) {
        if (done) return
        done = true
        // destroy() runs after the signal. Closing inside onError re-enters Quickshell.
        if (message) root.failed(message)
        destroy()
      }
      path: root.path
      Component.onCompleted: connected = true
      onError: finish("The service is not available.")
      onConnectedChanged: {
        if (connected) {
          write(request)
          flush()
        } else {
          finish("The service disconnected before it answered.")
        }
      }
      property Timer deadline: Timer {
        interval: 15000
        running: true
        onTriggered: socket.finish("Still waiting for the service. Check its status before trying again.")
      }
      parser: SplitParser {
        onRead: line => {
          try {
            const answer = JSON.parse(line)
            socket.finish(answer.ok ? "" : String(answer.message || "That did not work."))
          } catch (error) {
            socket.finish("The service sent an invalid answer.")
          }
        }
      }
    }
  }
}
