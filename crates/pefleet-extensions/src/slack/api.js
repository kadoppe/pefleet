// One fixed Web API request. Never pass the bearer or response through a shell.
const fs = require('node:fs')
async function call() {
  const {method, token, fields} = JSON.parse(fs.readFileSync(0, 'utf8'))
  const post = method === 'auth.test'
  if (method === 'search.messages') {
    const after = new Date(fields.after * 1000).toISOString().slice(0, 10)
    fields.query += ' after:' + after
    delete fields.after
  }
  const url = new URL('https://slack.com/api/' + method)
  if (!post) url.search = new URLSearchParams(fields)
  const response = await fetch(url, {
    method: post ? 'POST' : 'GET', redirect: 'error', signal: AbortSignal.timeout(8000),
    headers: {authorization: 'Bearer ' + token}
  })
  if (response.status === 429) {
    return {retry: Number(response.headers.get('retry-after')) || 60}
  }
  if (!response.ok) return {}
  const chunks = []
  let bytes = 0
  for await (const chunk of response.body) {
    bytes += chunk.length
    if (bytes > 2097152) throw Error()
    chunks.push(chunk)
  }
  const body = JSON.parse(Buffer.concat(chunks).toString())
  if (post) body.scopes = response.headers.get('x-oauth-scopes')
  return body
}
call().then(value => process.stdout.write(JSON.stringify(value))).catch(() => process.exit(1))
