import {createPublicKey, verify} from 'node:crypto'
import {readFileSync} from 'node:fs'
import {leafHash, verifyInclusion, verifyConsistency} from './merkle.ts'

export type Checkpoint = {size:number, root:string, signature:string}
export type Proof = {checkpoint:Checkpoint, path:string[]} & (
  {kind:'inclusion', index:number, entry:string} |
  {kind:'consistency', previous:Checkpoint}
)

// Bind the signature to both the tree size and the hashing protocol.
export function message(size:number, root:string) {
  return Buffer.from(`transparency/v1\n${size}\n${root}\n`)
}

export function validCheckpoint(c:Checkpoint, key:string): boolean {
  if (!Number.isSafeInteger(c.size) || c.size < 0 || typeof c.root !== 'string'
      || !/^[a-f0-9]{64}$/.test(c.root) || typeof c.signature !== 'string') return false
  const publicKey = createPublicKey({key:Buffer.from(key, 'base64'), format:'der', type:'spki'})
  const sig = Buffer.from(c.signature, 'base64')
  return publicKey.asymmetricKeyType === 'ed25519' && sig.length === 64
    && sig.toString('base64') === c.signature && verify(null, message(c.size,c.root), publicKey, sig)
}

export function verifyProof(proof:Proof, key:string) {
  try {
    const {checkpoint:c, path} = proof
    if (!Array.isArray(path) || !validCheckpoint(c, key)) return false
    if (proof.kind === 'inclusion') {
      return typeof proof.entry === 'string'
        && verifyInclusion(proof.index,c.size,leafHash(proof.entry),path,c.root)
    }
    return proof.kind === 'consistency' && validCheckpoint(proof.previous,key)
      && verifyConsistency(proof.previous.size,c.size,proof.previous.root,c.root,path)
  } catch {
    return false
  }
}

if (import.meta.main) {
  const [, , pinnedKey, proofFile, previousFile] = process.argv
  const proof:Proof = JSON.parse(readFileSync(proofFile, 'utf8'))
  if (!verifyProof(proof,pinnedKey)) throw new Error('invalid proof or public key')
  if (proof.kind === 'consistency') {
    const saved:Checkpoint = JSON.parse(readFileSync(previousFile, 'utf8'))
    if (saved.size !== proof.previous.size || saved.root !== proof.previous.root
        || saved.signature !== proof.previous.signature) throw new Error('different previous checkpoint')
  }
  console.log(JSON.stringify(proof.checkpoint))
}
