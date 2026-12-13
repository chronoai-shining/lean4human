import {test} from 'node:test'
import assert from 'node:assert/strict'
import {DatabaseSync} from 'node:sqlite'
import {mkdtempSync, rmSync, unlinkSync} from 'node:fs'
import {tmpdir} from 'node:os'
import {join} from 'node:path'
import {Ledger} from './ledger.ts'
import {verifyProof} from './verify.ts'

function volume(t: import('node:test').TestContext) {
  const dir = mkdtempSync(join(tmpdir(), 'transparency-'))
  t.after(() => rmSync(dir, {recursive:true, force:true}))
  return dir
}

test('restart, replay and a new event reverting to old data preserve old proofs', t => {
  const dir = volume(t)
  let log = new Ledger(dir)
  const key = log.publicKey
  const empty = log.checkpoint()
  assert.equal(empty.size, 0)
  assert.equal(log.append('one', {value:'A'}), 0)
  const first = log.inclusion(0, 1)
  assert.equal(log.append('two', {value:'B'}), 1)
  assert.throws(() => log.append('one', {value:'C'}), /conflict/)
  log.close()
  log = new Ledger(dir)
  assert.equal(log.publicKey, key)
  assert.equal(log.append('one', {value:'A'}), 0)
  assert.equal(log.append('three', {value:'A'}), 2)
  assert.deepEqual(log.inclusion(0, 1), first)
  assert.equal(verifyProof(first, key), true)
  assert.equal(verifyProof(log.consistency(0, 3), key), true)
  const proof = log.consistency(1, 3)
  assert.deepEqual(proof.previous, first.checkpoint)
  assert.equal(verifyProof(proof, key), true)
  assert.equal(verifyProof({...first, entry:first.entry+' '}, key), false)
  assert.equal(verifyProof({...proof, previous:empty}, key), false)
  assert.equal(verifyProof({...first, checkpoint:{...first.checkpoint, signature:''}}, key), false)
  const other = new Ledger(volume(t))
  assert.equal(verifyProof(first, other.publicKey), false)
  other.close()
  log.close()
})

test('failed checkpoint rolls back the entry and nodes, and SQL history is immutable', t => {
  const dir = volume(t)
  const log = new Ledger(dir)
  const db = new DatabaseSync(join(dir,'log.sqlite'))
  db.exec("CREATE TRIGGER fault BEFORE INSERT ON checkpoints BEGIN SELECT RAISE(ABORT,'fault'); END")
  assert.throws(() => log.append('a',1), /fault/)
  assert.equal(log.checkpoint().size,0)
  db.exec('DROP TRIGGER fault')
  assert.equal(log.append('a',1),0)
  for (const table of ['entries','nodes','checkpoints']) {
    assert.throws(() => db.exec('DELETE FROM '+table), /immutable/)
    assert.throws(() => db.exec('UPDATE '+table+' SET rowid=rowid'), /immutable/)
  }
  log.close()
  db.exec("DROP TRIGGER entries_update; UPDATE entries SET entry='{}'")
  db.close()
  assert.throws(() => new Ledger(dir), /corrupt/)
})

test('lost signing material cannot create a replacement identity', t => {
  const dir = volume(t)
  new Ledger(dir).close()
  unlinkSync(join(dir,'signing.pem'))
  assert.throws(() => new Ledger(dir), /ENOENT/)
})
