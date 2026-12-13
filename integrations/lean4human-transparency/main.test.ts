import {test} from 'node:test'
import assert from 'node:assert/strict'
import {schedule} from './main.ts'

test('finish a failed scan before resuming and stop without scheduling another', async () => {
  const controller = new AbortController()
  const events:string[] = []
  await schedule(controller.signal,async () => {
    events.push('begin')
    await Promise.resolve()
    if (events.length === 1) throw new Error('source down')
    events.push('success')
    controller.abort()
  }, async () => { events.push('delay') }, () => events.push('report'))
  assert.deepEqual(events,['begin','report','delay','begin','success'])
})

test('stop while waiting cancels sleep', async () => {
  const controller = new AbortController()
  let runs = 0
  await schedule(controller.signal, async () => { runs++ }, async () => {
    controller.abort()
    controller.signal.throwIfAborted()
  })
  assert.equal(runs,1)
})
