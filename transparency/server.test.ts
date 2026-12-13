import {test} from 'node:test'
import assert from 'node:assert/strict'
import {mkdtempSync,rmSync} from 'node:fs'
import {tmpdir} from 'node:os'
import {join} from 'node:path'
import {Ledger} from './ledger.ts'
import {read} from './server.ts'
import {verifyProof} from './verify.ts'

test('public API serves pinned proofs and rejects writes, malformed and absent indices', t => {
  const dir = mkdtempSync(join(tmpdir(), 'read-'))
  const log = new Ledger(dir)
  t.after(() => { log.close(); rmSync(dir,{recursive:true,force:true}) })
  const get = (p:string) => read(log,'GET',p)
  assert.equal(read(log,'POST','/v1/checkpoint')[0],405)
  assert.equal(get('/v1/inclusion/0/0')[0],404)
  assert.equal(get('/v1/checkpoint/9007199254740992')[0],404)
  assert.equal(get('/v1/inclusion/-1/0')[0],404)
  assert.equal(get('/signing.pem')[0],404)
  assert.deepEqual(get('/'),[200,log.checkpoint(0)])
  log.append('one',{index:1})
  log.append('two',{index:2})
  assert.deepEqual(get('/v1/checkpoint'), [200,log.checkpoint()])
  assert.deepEqual(get('/'),get('/v1/checkpoint'))
  assert.deepEqual(get('/v1/key'), [200,{publicKey:log.publicKey}])
  for (const path of ['/v1/inclusion/0/1','/v1/consistency/1/2']) {
    const [status, proof] = get(path)
    assert.equal(status,200)
    assert.equal(verifyProof(proof as ReturnType<Ledger['inclusion']>, log.publicKey),true)
  }
})
