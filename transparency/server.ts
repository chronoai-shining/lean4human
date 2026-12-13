import {createServer} from 'node:http'
import {once} from 'node:events'
import {Ledger} from './ledger.ts'

export function read(log:Ledger, method:string, path:string): [number,unknown] {
  if (method !== 'GET') return [405,{error:'read only'}]
  if (path === '/healthz') return [200,{ready:true}]
  if (path === '/v1/key') return [200,{publicKey:log.publicKey}]
  if (path === '/' || path === '/v1/checkpoint') return [200,log.checkpoint()]
  const match = /^\/v1\/(inclusion|consistency|checkpoint)\/(0|[1-9]\d{0,15})(?:\/(0|[1-9]\d{0,15}))?$/.exec(path)
  if (match) {
    const [,kind,a,b] = match
    const index = Number(a)
    const size = Number(b)
    const latest = log.checkpoint().size
    if (kind === 'checkpoint' && b === undefined && index <= latest) return [200,log.checkpoint(index)]
    if (size <= latest) {
      if (kind === 'inclusion' && index < size) return [200,log.inclusion(index,size)]
      if (kind === 'consistency' && index <= size) return [200,log.consistency(index,size)]
    }
  }
  return [404,{error:'unknown resource'}]
}

type Task = (log:Ledger,signal:AbortSignal) => Promise<void>

export async function serve(task?:Task) {
  const dir = process.env.LOG_DIR
  if (!dir) throw new Error('LOG_DIR required')
  const log = new Ledger(dir)
  const stop = new AbortController()
  const terminate = () => stop.abort()
  const server = createServer((req,res) => {
    try {
      const [status,body] = read(log,req.method ?? '',req.url ?? '')
      res.writeHead(status,{'Content-Type':'application/json','Cache-Control':'no-store'})
      res.end(JSON.stringify(body))
    } catch (error) {
      console.error('log read failed',error)
      res.writeHead(500).end()
    }
  })
  try {
    server.listen(Number(process.env.PORT ?? 8080),'0.0.0.0')
    await once(server,'listening')
    process.once('SIGTERM',terminate)
    process.once('SIGINT',terminate)
    console.log(JSON.stringify({publicKey:log.publicKey,checkpoint:log.checkpoint()}))
    if (task) await task(log,stop.signal)
    else await once(stop.signal,'abort')
  } finally {
    process.off('SIGTERM',terminate)
    process.off('SIGINT',terminate)
    await new Promise<void>(done => server.close(() => done()))
    log.close()
  }
}

if (import.meta.main) await serve()
