import assert from 'node:assert/strict'
import { once } from 'node:events'
import { createServer, get } from 'node:http'
import test from 'node:test'
import { apiProxy } from './vite.config.ts'

test('rotate per connection, skip a stopped replica, then use it after recovery', async t => {
  const servers = [0, 1, 2].map(i => createServer((_, res) => res.end(String(i))))
  t.after(() => servers.forEach(server => server.close()))
  const ports = await Promise.all(servers.map(async server => {
    server.listen(0, '127.0.0.1')
    await once(server, 'listening')
    return server.address().port
  }))
  const { ws, target, agent } = apiProxy(ports)
  assert.equal(ws, true)
  const read = () => new Promise((resolve, reject) => {
    get(target, { agent }, res => {
      let body = ''
      res.on('data', chunk => body += chunk)
      res.on('end', () => resolve(body))
    }).on('error', reject)
  })
  assert.deepEqual(await Promise.all([read(), read(), read()]), ['0', '1', '2'])
  servers[0].close()
  await once(servers[0], 'close')
  assert.equal(await read(), '1')
  servers[0].listen(ports[0], '127.0.0.1')
  await once(servers[0], 'listening')
  assert.deepEqual(await Promise.all([read(), read(), read()]), ['1', '2', '0'])
  await Promise.all(servers.map(server => new Promise(resolve => server.close(resolve))))
  await assert.rejects(read(), { code: 'ECONNREFUSED' })
})
