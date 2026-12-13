import {createPrivateKey, createPublicKey, generateKeyPairSync, sign, type KeyObject} from 'node:crypto'
import {existsSync, mkdirSync, readFileSync, writeFileSync} from 'node:fs'
import {join} from 'node:path'
import {DatabaseSync} from 'node:sqlite'
import * as tree from './merkle.ts'
import {message, validCheckpoint, type Checkpoint} from './verify.ts'

export class Ledger {
  readonly publicKey: string
  #signer: KeyObject
  #db: DatabaseSync

  constructor(dir: string) {
    mkdirSync(dir, {recursive:true, mode:0o700})
    const file = join(dir, 'log.sqlite')
    const key = join(dir, 'signing.pem')
    const fresh = !existsSync(file)
    if (fresh) {
      const {privateKey} = generateKeyPairSync('ed25519')
      writeFileSync(key, privateKey.export({format:'pem',type:'pkcs8'}),
        {mode:0o600, flag:'wx', flush:true})
    }
    this.#signer = createPrivateKey(readFileSync(key))
    this.publicKey = createPublicKey(this.#signer).export({type:'spki',format:'der'}).toString('base64')
    this.#db = new DatabaseSync(file)
    try {
      this.#db.exec('PRAGMA synchronous=FULL; PRAGMA busy_timeout=5000; PRAGMA recursive_triggers=ON')
      this.#transaction(() => {
        if (fresh) this.#init()
        this.#audit()
      })
    } catch (error) {
      this.close()
      throw error
    }
  }

  #init() {
    this.#db.exec(`
      CREATE TABLE entries (idx INTEGER PRIMARY KEY, id TEXT UNIQUE NOT NULL, entry TEXT NOT NULL) STRICT;
      CREATE TABLE nodes (start INTEGER, count INTEGER, hash TEXT NOT NULL, PRIMARY KEY(start,count)) STRICT;
      CREATE TABLE checkpoints (size INTEGER PRIMARY KEY, root TEXT NOT NULL, signature TEXT NOT NULL) STRICT;
    `)
    for (const table of ['entries','nodes','checkpoints']) {
      for (const op of ['update','delete']) {
        this.#db.exec(`CREATE TRIGGER ${table}_${op} BEFORE ${op} ON ${table}
          BEGIN SELECT RAISE(ABORT, 'immutable'); END`)
      }
    }
    this.#seal(0)
  }

  #transaction<T>(f:()=>T):T {
    this.#db.exec('BEGIN IMMEDIATE')
    try {
      const result = f()
      this.#db.exec('COMMIT')
      return result
    } catch (error) {
      if (this.#db.isTransaction) this.#db.exec('ROLLBACK')
      throw error
    }
  }

  #read = (start:number, count:number):string => {
    const node = this.#db.prepare('SELECT hash FROM nodes WHERE start=? AND count=?').get(start,count)
    if (!node) throw new Error('corrupt tree')
    return node.hash as string
  }

  #seal(size:number) {
    const root = tree.root(size, this.#read)
    const signature = sign(null, message(size,root), this.#signer).toString('base64')
    this.#db.prepare('INSERT INTO checkpoints VALUES (?,?,?)').run(size, root, signature)
  }

  #audit() {
    const size = this.checkpoint().size
    let nodes = 0
    const check = (n:number) => {
      const c = this.checkpoint(n)
      if (tree.root(n,this.#read) !== c.root || !validCheckpoint(c,this.publicKey)) {
        throw new Error('corrupt checkpoint or wrong key')
      }
    }
    check(0)
    for (let i=0; i<size; i++) {
      const row = this.#db.prepare('SELECT entry,id FROM entries WHERE idx=?').get(i)
      if (!row || JSON.parse(row.entry as string).id !== row.id) throw new Error('corrupt entry')
      tree.append(i,tree.leafHash(row.entry as string),this.#read,(start,count,hash) => {
        if (hash !== this.#read(start,count)) throw new Error('corrupt node')
        nodes++
      })
      check(i+1)
    }
    for (const [table,count] of [['entries',size],['nodes',nodes],['checkpoints',size+1]]) {
      if (this.#db.prepare(`SELECT count(*) AS total FROM ${table}`).get()?.total !== count) {
        throw new Error('corrupt ledger')
      }
    }
  }

  append(id:string, data:unknown):number {
    const payload = JSON.stringify(data)
    if (!id || !payload) throw new Error('missing event')
    return this.#transaction(() => {
      const prior = this.#db.prepare('SELECT idx,entry FROM entries WHERE id=?').get(id)
      if (prior) {
        if (JSON.stringify(JSON.parse(prior.entry as string).data) !== payload) {
          throw new Error('event identity conflict')
        }
        return prior.idx as number
      }
      const index = this.checkpoint().size
      const entry = JSON.stringify({id,recordedAt:new Date().toISOString(),data})
      this.#db.prepare('INSERT INTO entries VALUES (?,?,?)').run(index,id,entry)
      const insert = this.#db.prepare('INSERT INTO nodes VALUES (?,?,?)')
      tree.append(index,tree.leafHash(entry),this.#read,(start,count,hash) => insert.run(start,count,hash))
      this.#seal(index+1)
      return index
    })
  }

  checkpoint(size?:number):Checkpoint {
    const c = size === undefined
      ? this.#db.prepare('SELECT * FROM checkpoints ORDER BY size DESC LIMIT 1').get()
      : this.#db.prepare('SELECT * FROM checkpoints WHERE size=?').get(size)
    if (!c) throw new RangeError('unknown checkpoint')
    return {size:c.size as number,root:c.root as string,signature:c.signature as string}
  }

  inclusion(index:number,size:number) {
    const checkpoint = this.checkpoint(size)
    const path = tree.inclusion(index,size,this.#read)
    const entry = this.#db.prepare('SELECT entry FROM entries WHERE idx=?').get(index)?.entry
    if (typeof entry !== 'string') throw new Error('missing entry')
    return {kind:'inclusion' as const, checkpoint,index,entry,path}
  }

  consistency(from:number,size:number) {
    return {kind:'consistency' as const, previous:this.checkpoint(from),
      checkpoint:this.checkpoint(size),path:tree.consistency(from,size,this.#read)}
  }

  close() { this.#db.close() }
}
