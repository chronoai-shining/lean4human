import {setTimeout as sleep} from 'node:timers/promises'
import {serve} from '../../transparency/server.ts'
import {collect} from './source.ts'

export async function schedule(signal:AbortSignal, scan:()=>Promise<void>,
  delay:()=>Promise<void>, report:(error:unknown)=>void = console.error) {
  while (!signal.aborted) {
    try {
      await scan()
    } catch (error) {
      if (!signal.aborted) report(error)
    }
    if (!signal.aborted) {
      try { await delay() }
      catch (error) { if (!signal.aborted) throw error }
    }
  }
}

if (import.meta.main) {
  const origin = new URL(process.env.SOURCE_URL ?? '')
  if (origin.protocol !== 'https:' || origin.username || origin.password) throw Error('expected public HTTPS origin')
  await serve((log,signal) => schedule(signal, async () => {
    await collect(origin.origin,(id,data) => log.append(id,data),signal)
    console.log(JSON.stringify({collected:log.checkpoint()}))
  }, () => sleep(3600_000,undefined,{signal})))
}
