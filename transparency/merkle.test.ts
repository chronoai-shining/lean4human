import { strict as assert } from "node:assert";
import { test } from "node:test";
import {
  append, consistency, inclusion, leafHash, root, verifyConsistency, verifyInclusion,
} from "./merkle.ts";

function tree(entries: string[]) {
  const nodes = new Map<string, string>();
  function read(start: number, count: number): string {
    const hash = nodes.get([start, count].join("/"));
    assert.ok(hash, "only completed subtrees can be read");
    return hash;
  }
  function write(start: number, count: number, hash: string) {
    assert.equal(start % count, 0);
    const id = [start, count].join("/");
    assert.equal(nodes.has(id), false, "history is append-only");
    nodes.set(id, hash);
  }
  entries.forEach((entry, i) => append(i, leafHash(entry), read, write));
  return { read, write, nodes };
}

// SHA-256 vectors from https://github.com/transparency-dev/merkle/blob/v0.0.2/testonly/constants.go
const entries = ["", "\0", "\x10", " !", "01", "@ABC", "PQRSTUVW", "\x60abcdefghijklmno"];
const roots = [
  "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
  "6e340b9cffb37a989ca544e6bb780a2c78901d3fb33738768511a30617afa01d",
  "fac54203e7cc696cf0dfcb42c92a1d9dbaf70ad9e621f4bd8d98662f00e3c125",
  "aeb6bcfe274b70a14fb067a5e5578264db0fa9b51af5e0ba159158f329e06e77",
  "d37ee418976dd95753c1c73862b9398fa2a2cf9b4ff0fdfe8b30cd95209614b7",
  "4e3bbb1f7b478dcfe71fb631631519a3bca12c9aefca1612bfce4c13a86264d4",
  "76e67dadbcdf1e10e1b74ddc608abd2f98dfb16fbce75277b5232a127f2087ef",
  "ddb89be403809e325750d3d263cd78929c2942b7942a34b77e122c9594a74c8c",
  "5dc9da79a70659a9ad559cb701ded9a2ab9d823aad2f4960cfe370eff4604328",
];

test("append preserves every SHA-256 history root in 15 immutable nodes", () => {
  const { read, nodes } = tree(entries);
  assert.equal(nodes.size, 15);
  roots.forEach((expected, size) => assert.equal(root(size, read), expected));
});

test("RFC 9162 section 2.1.5 paths after seven entries", () => {
  const { read } = tree(entries);
  const [, b, c, d, , f, j] = entries.map(leafHash);
  const g = roots[2], h = read(2, 2), i = read(4, 2), k = roots[4];
  const l = root(3, (offset, count) => read(offset + 4, count));
  assert.deepEqual(inclusion(0, 7, read), [b, h, l]);
  assert.deepEqual(inclusion(3, 7, read), [c, g, l]);
  assert.deepEqual(inclusion(4, 7, read), [f, j, k]);
  assert.deepEqual(inclusion(6, 7, read), [i, k]);
  assert.deepEqual(consistency(3, 7, read), [c, d, g, l]);
  assert.deepEqual(consistency(4, 7, read), [l]);
  assert.deepEqual(consistency(6, 7, read), [i, j, k]);
});

test("independent verification of every leaf and prefix through size 33", () => {
  const hashes = Array.from({ length: 33 }, (_, n) => String(n));
  const { read } = tree(hashes);
  for (let size = 0; size <= hashes.length; size++) {
    const target = root(size, read);
    for (let i = 0; i <= size; i++) {
      const old = root(i, read);
      const prefix = consistency(i, size, read);
      assert.ok(verifyConsistency(i, size, old, target, prefix));
      assert.ok(!verifyConsistency(i, size, old, target, [...prefix, old]));
      if (prefix.length) {
        assert.ok(!verifyConsistency(i, size, old, target, prefix.slice(1)));
        assert.ok(!verifyConsistency(i, size, roots[0], target, prefix));
        assert.ok(!verifyConsistency(i, size, old, target, prefix.with(0, roots[0])));
      }
      if (i === size) continue;
      const leaf = leafHash(hashes[i]);
      const path = inclusion(i, size, read);
      assert.ok(verifyInclusion(i, size, leaf, path, target));
      assert.ok(!verifyInclusion(i, size, roots[0], path, target));
      assert.ok(!verifyInclusion(i, size, leaf, [...path, leaf], target));
      if (path.length) {
        assert.ok(!verifyInclusion(i, size, leaf, path.slice(1), target));
        assert.ok(!verifyInclusion(i, size, leaf, path.with(0, roots[0]), target));
      }
    }
  }
});

test("a new leaf beyond a full 32-bit index range needs only its left sibling", () => {
  const width = 2 ** 40;
  const read = (start: number, count: number) => {
    if (start === 0 && count === width) return roots[5];
    if (start === width && count === 1) return roots[1];
    throw new Error("Unaligned large subtree read");
  };
  const target = root(width + 1, read);
  assert.deepEqual(inclusion(width, width + 1, read), [roots[5]]);
  assert.ok(verifyInclusion(width, width + 1, roots[1], [roots[5]], target));
  assert.deepEqual(consistency(width, width + 1, read), [roots[1]]);
  assert.ok(verifyConsistency(width, width + 1, roots[5], target, [roots[1]]));
});

test("malformed hashes and impossible indices are rejected", () => {
  const { read, write } = tree(entries);
  for (const invalid of [-1, 0.5, NaN, Infinity, 2 ** 53]) {
    assert.throws(() => root(invalid, read));
    assert.throws(() => append(invalid, roots[1], read, write));
    assert.ok(!verifyInclusion(invalid, 1, roots[1], [], roots[1]));
    assert.ok(!verifyConsistency(invalid, 1, roots[1], roots[1], []));
  }
  assert.throws(() => inclusion(0, 0, read));
  assert.throws(() => inclusion(1, 1, read));
  assert.throws(() => consistency(2, 1, read));
  assert.throws(() => append(8, "bad", read, write));
  assert.ok(!verifyConsistency(1, 1, roots[1], roots[2], []));
  assert.ok(!verifyConsistency(0, 0, roots[1], roots[1], []));
  assert.ok(!verifyConsistency(0, 1, roots[1], roots[1], []));
  assert.ok(!verifyConsistency(2, 1, roots[2], roots[1], []));
  assert.ok(!verifyInclusion(0, 0, roots[0], [], roots[0]));
  for (const bad of ["", "z".repeat(64), roots[1] + "!", roots[1].toUpperCase()]) {
    assert.ok(!verifyInclusion(0, 1, bad, [], bad));
    assert.ok(!verifyConsistency(1, 1, bad, bad, []));
    assert.ok(!verifyInclusion(1, 2, read(1, 1), [bad], roots[2]));
  }
});
