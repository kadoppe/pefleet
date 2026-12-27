// The parent supplies the connection URL once, then acknowledgments after storage.
const lines = require('node:readline').createInterface({input: process.stdin})
let socket
let timer
function arm(ms) {
  clearTimeout(timer)
  timer = setTimeout(() => process.exit(1), ms)
}
arm(15000)
lines.on('close', () => process.exit(0))
lines.on('line', line => {
  if (socket) {
    socket.send(line)
    return
  }
  const url = new URL(line)
  if (url.protocol !== 'wss:' || !url.hostname.endsWith('.slack.com') ||
      url.port || url.username || url.password) process.exit(1)
  socket = new WebSocket(url)
  socket.onmessage = event => {
    if (typeof event.data !== 'string' || event.data.length > 1048576) process.exit(1)
    const frame = JSON.parse(event.data)
    if (frame.type === 'hello') arm(3600000)
    process.stdout.write(JSON.stringify(frame) + '\n')
    if (process.stdout.writableLength > 2097152) process.exit(1)
  }
  socket.onclose = socket.onerror = () => process.exit(1)
})
