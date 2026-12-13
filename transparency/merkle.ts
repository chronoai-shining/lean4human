import { createHash } from "node:crypto";

// RFC 9162 section 2.1. Stored ranges are aligned, complete binary trees.
type Read = (start: number, count: number) => string;
type Write = (start: number, count: number, hash: string) => void;
const empty = createHash("sha256").digest("hex");

function validHash(hash: string): boolean {
  return typeof hash === "string" && /^[a-f0-9]{64}$/.test(hash);
}

function validSize(n: number): boolean {
  return Number.isSafeInteger(n) && n >= 0;
}

export function leafHash(entry: string): string {
  return createHash("sha256").update("\x00").update(entry, "utf8").digest("hex");
}

function branch(left: string, right: string): string {
  return createHash("sha256").update("\x01").update(left, "hex").update(right, "hex").digest("hex");
}

function stored(read: Read, start: number, count: number): string {
  const hash = read(start, count);
  if (!validHash(hash)) throw new Error("Invalid stored Merkle node");
  return hash;
}

export function append(index: number, hash: string, read: Read, write: Write): void {
  if (!validSize(index) || !validSize(index + 1) || !validHash(hash)) {
    throw new RangeError("Invalid Merkle leaf");
  }
  write(index, 1, hash);
  // Carry each completed right subtree up into its new parent.
  for (let width = 1; index % (2 * width) !== 0; width *= 2) {
    index -= width;
    hash = branch(stored(read, index, width), hash);
    write(index, 2 * width, hash);
  }
}

// Largest power of two strictly below n. Avoid JS bitwise truncation at 32 bits
// and log2 rounding at the upper limit of safe integers.
function split(n: number): number {
  const width = 2 ** Math.floor(Math.log2(n));
  return width >= n ? width / 2 : width;
}

function subtree(start: number, count: number, read: Read): string {
  if (count === 1) return stored(read, start, count);
  const left = split(count);
  if (count === 2 * left) return stored(read, start, count);
  return branch(stored(read, start, left), subtree(start + left, count - left, read));
}

export function root(size: number, read: Read): string {
  if (!validSize(size)) throw new RangeError("Invalid tree size");
  return size === 0 ? empty : subtree(0, size, read);
}

// Both proofs follow a leaf up the tree. For a prefix we can start at the
// largest complete subtree ending at the prefix boundary. Its hash is already
// known to the verifier exactly when that subtree starts at zero.
function path(index: number, size: number, prefix: boolean, read: Read): string[] {
  const proof: string[] = [];
  function visit(start: number, count: number) {
    if (prefix && start + count === index + 1) {
      if (start > 0) proof.push(subtree(start, count, read));
      return;
    }
    if (count === 1) return;
    const left = split(count);
    if (index < start + left) {
      visit(start, left);
      proof.push(subtree(start + left, count - left, read));
    } else {
      visit(start + left, count - left);
      proof.push(stored(read, start, left));
    }
  }
  visit(0, size);
  return proof;
}

export function inclusion(index: number, size: number, read: Read): string[] {
  if (!validSize(size) || !validSize(index) || index >= size) throw new RangeError("Invalid leaf index");
  return path(index, size, false, read);
}

export function consistency(from: number, size: number, read: Read): string[] {
  if (!validSize(size) || !validSize(from) || from > size) throw new RangeError("Invalid tree prefix");
  return from === 0 ? [] : path(from - 1, size, true, read);
}

// RFC 9162 sections 2.1.3.2 and 2.1.4.2. Reconstruct the advertised root
// from the proof alone. Only left siblings contribute to the older prefix.
function verify(index: number, last: number, seed: string, proof: string[], expected: string, prefix?: string): boolean {
  if (!validHash(seed)) return false;
  let current = seed;
  let previous = seed;
  for (const sibling of proof) {
    if (last === 0 || !validHash(sibling)) return false;
    if (index % 2 || index === last) {
      current = branch(sibling, current);
      if (prefix !== undefined) previous = branch(sibling, previous);
      // A rightmost node with no sibling crosses levels without a hash.
      while (index > 0 && index % 2 === 0) {
        index /= 2;
        last = Math.floor(last / 2);
      }
    } else {
      current = branch(current, sibling);
    }
    index = Math.floor(index / 2);
    last = Math.floor(last / 2);
  }
  return last === 0 && current === expected && (prefix === undefined || previous === prefix);
}

export function verifyInclusion(index: number, size: number, hash: string, proof: string[], expected: string): boolean {
  return validSize(size) && validSize(index) && index < size && Array.isArray(proof)
    && verify(index, size - 1, hash, proof, expected);
}

export function verifyConsistency(from: number, size: number, oldRoot: string, newRoot: string, proof: string[]): boolean {
  if (!validSize(size) || !validSize(from) || from > size || !validHash(oldRoot)
      || !validHash(newRoot) || !Array.isArray(proof) || proof.length > 54) return false;
  if (from === 0) return !proof.length && oldRoot === empty && (size !== 0 || newRoot === empty);
  if (from === size) return !proof.length && oldRoot === newRoot;
  let index = from - 1;
  let last = size - 1;
  while (index % 2) {
    index = Math.floor(index / 2);
    last = Math.floor(last / 2);
  }
  if (index === 0) return verify(index, last, oldRoot, proof, newRoot, oldRoot);
  return verify(index, last, proof[0], proof.slice(1), newRoot, oldRoot);
}
