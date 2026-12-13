const test = require('node:test')
const assert = require('node:assert/strict')
const guard = require('./template-contract.cjs')

const site = 'the-omega-institute/lean4human'
const template = site + '-prover-template'
const staging = template + '-staging'
const base = 'a'.repeat(40)
const head = 'b'.repeat(40)
const common = 'c'.repeat(40)
const path = 'spec/template-contract.zh.md'
const workflow = '.github/workflows/template-contract.yml'

function request(repo, change, authorization) {
  const [owner, name] = repo.split('/')
  const ref = repo === site ? 'dev' : 'main'
  const context = {
    repo: { owner, repo: name }, runId: 1,
    payload: { workflow_run: { head_sha: head, head_branch: 'test', head_repository: { id: 42, owner: { login: owner } } } }
  }
  const checks = []
  const pull = { state: 'open', number: 12, base: { ref, sha: base }, head: { sha: head, repo: { id: 42 } } }
  const github = { paginate: async () => [pull], rest: {
    pulls: { get: async () => ({ data: pull }) },
    repos: { compareCommitsWithBasehead: async args => {
      assert.equal(args.basehead, base + '...' + head)
      return { data: { merge_base_commit: { sha: common } } }
    } },
    git: { getTree: async ({ tree_sha, recursive }) => {
      assert.ok([common, head].includes(tree_sha))
      assert.equal(recursive, '1')
      const data = { truncated: false, tree: [{ path, mode: '100644', sha: base }] }
      if (tree_sha === head) change(data)
      return { data }
    } },
    checks: { create: async value => checks.push(value) }
  } }
  return { checks, context, pull, run: () => guard(github, context, authorization) }
}

test('production hotfixes and batch releases require their own contract check', async () => {
  const grant = site + '#12@' + base + '..' + head
  const production = (authorization, name, source = site, manual = false) => {
    const req = request(site, data => data.tree.pop(), authorization)
    if (manual) req.context.payload = { inputs: { pr: '12' } }
    req.pull.base.ref = 'main'
    req.pull.head.ref = name
    req.pull.head.repo.full_name = source
    return req
  }
  for (const name of ['hotfix/1121', 'release/current']) {
    for (const manual of [false, true]) {
      const req = production(grant, name, site, manual)
      await req.run()
      assert.equal(req.checks[0].name, 'Template contract authorization (main)')
      assert.equal(req.checks[0].conclusion, 'success')
      await assert.rejects(production('', name, site, manual).run, /authorization/)
    }
  }
  await assert.rejects(production(grant, 'release/custom').run, /one open PR/)
  await assert.rejects(production(grant, 'hotfix/1121', 'fork/site').run, /one open PR/)
})

test('a workflow run attached to another pull request cannot authorize this pull request', async () => {
  const req = request(site, () => {})
  req.context.payload.workflow_run.pull_requests = [{ number: 11 }]
  await assert.rejects(req.run, /one open PR/)
  assert.equal(req.checks.length, 0)
  req.context.payload.workflow_run.pull_requests = [{ number: 12 }]
  await req.run()
  assert.equal(req.checks[0].name, 'Template contract authorization')
})

test('stale events cannot select a different PR, manual recovery uses the current PR', async () => {
  const { run, context, checks } = request(site, () => {})
  context.payload.workflow_run.head_sha = common
  await assert.rejects(run, /one open PR/)
  assert.equal(checks.length, 0)
  context.payload = { inputs: { pr: '12' } }
  await run()
  assert.equal(checks[0].head_sha, head)
})

test('unrelated changes use the PR fork point, not a moving target tip', async () => {
  const { checks, run } = request(site, data => data.tree.push({ path: 'README.md', sha: head }))
  await run()
  assert.equal(checks.length, 1)
  assert.equal(checks[0].head_sha, head)
  assert.equal(checks[0].conclusion, 'success')
})

test('deletion, rename, content and mode changes need authorization', async () => {
  for (const change of [
    data => data.tree.pop(),
    data => { data.tree[0].path = 'unprotected.md' },
    data => { data.tree[0].mode = '120000' },
    data => { data.tree[0].sha = head }
  ]) {
    const { checks, run } = request(site, change)
    await assert.rejects(run, /authorization/)
    assert.equal(checks[0].conclusion, 'failure')
  }
})

test('both callers, the contract fixture, the guard and template inputs are protected', async () => {
  for (const [repo, paths] of [
    [site, [workflow, '.github/template-contract.cjs', '.github/template-contract.test.cjs',
      'api/tests/fixtures/mathesis/template-contract.json']],
    [template, ['.github/workflows/layer-lean4human-contract.yml', 'lean/targets.json', '.github/workflows/paper-proof.yml',
      '.github/workflows/layer-lean4human-problem-input.yml', '.github/problem-input.cjs', '.github/problem-input.json',
      '.github/workflows/paper-publish.yml', '.chrono-harness/template-answers.yml',
      'lean/engineering/.chrono-harness/template-answers.yml']]
  ]) {
    for (const file of paths) {
      const { run } = request(repo, data => data.tree.push({ path: file, sha: head }))
      await assert.rejects(run, /authorization/, file)
    }
  }
})

test('authorization is scoped to one repository, PR, base and head', async () => {
  const change = data => data.tree.pop()
  const grant = site + '#12@' + base + '..' + head
  await request(site, change, grant).run()
  for (const invalid of ['', 'true', grant.replace(site, template), grant.replace('#12', '#11'),
    grant.replace(base, common), grant.replace(head, common), grant + '\n']) {
    await assert.rejects(request(site, change, invalid).run, /authorization/)
  }
})

test('the staging template uses the same paths and a separate grant', async () => {
  const add = data => data.tree.push({path: '.github/problem-input.json', mode: '100644', sha: head})
  const grant = staging + '#12@' + base + '..' + head
  await request(staging, add, grant).run()
  await assert.rejects(request(staging, add, grant.replace(staging, template)).run, /authorization/)
  await assert.rejects(request(template, add, grant).run, /authorization/)
  await assert.rejects(request(staging, add, '').run, /authorization/)
})

test('missing evidence cannot be authorized, and copies cannot use this check', async () => {
  const grant = site + '#12@' + base + '..' + head
  const { run, checks } = request(site, data => { data.truncated = true }, grant)
  await assert.rejects(run, /tree/)
  assert.equal(checks[0].conclusion, 'failure')
  await assert.rejects(request('lean4human/example', () => {}).run, /repository/)
})
