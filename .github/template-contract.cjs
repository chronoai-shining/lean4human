// Both repositories run this guard from a trusted revision, never from the PR.
const site = 'the-omega-institute/lean4human'
const template = site + '-prover-template'
const workflow = '.github/workflows/template-contract.yml'
const contracts = new Map([
  [site, { branch: 'dev', paths: [
    workflow, '.github/template-contract.cjs', '.github/template-contract.test.cjs',
    'spec/template-contract.zh.md', 'api/tests/fixtures/mathesis/template-contract.json'
  ] }],
  [template, { branch: 'main', paths: [
    '.github/workflows/layer-lean4human-problem-input.yml', '.github/problem-input.cjs', '.github/problem-input.json',
    '.github/workflows/layer-lean4human-contract.yml', 'lean/targets.json', '.github/workflows/paper-proof.yml',
    '.github/workflows/paper-publish.yml', '.chrono-harness/template-answers.yml',
    'lean/engineering/.chrono-harness/template-answers.yml'
  ] }]
])
contracts.set(template + '-staging', contracts.get(template))

async function snapshot(github, repo, sha, paths) {
  const { data } = await github.rest.git.getTree({ ...repo, tree_sha: sha, recursive: '1' })
  if (data.truncated !== false || !Array.isArray(data.tree)) throw Error('Incomplete Git tree')
  const files = new Map()
  for (const { path, mode, sha } of data.tree) {
    if (paths.includes(path)) files.set(path, mode + ':' + sha)
  }
  return files
}

module.exports = async function guard(github, context, authorization) {
  const repo = context.repo
  const slug = repo.owner + '/' + repo.repo
  const contract = contracts.get(slug)
  if (!contract) throw Error('Invalid repository')
  const run = context.payload.workflow_run
  const requested = context.payload.inputs?.pr
  const candidates = run
    ? await github.paginate(github.rest.pulls.list, {
        ...repo, state: 'open', head: run.head_repository.owner.login + ':' + run.head_branch
      })
    : [(await github.rest.pulls.get({ ...repo, pull_number: Number(requested) })).data]
  const production = pr => slug === site && pr.base.ref === 'main' &&
    pr.head.repo?.full_name === site &&
    (pr.head.ref === 'release/current' || pr.head.ref?.startsWith('hotfix/'))
  const linkedPulls = run?.pull_requests ?? []
  const matches = candidates.filter(pr => pr.state === 'open' && (pr.base.ref === contract.branch || production(pr)) &&
    (run ? pr.head.sha === run.head_sha && pr.head.repo?.id === run.head_repository.id &&
      (linkedPulls.length === 0 || linkedPulls.some(link => link.number === pr.number)) :
      pr.number === Number(requested)))
  if (matches.length !== 1) throw Error('Expected one open PR with the requested head')
  const { base, head, number } = matches[0]
  const oid = /^[0-9a-f]{40}$/
  if (!Number.isSafeInteger(number) || number < 1 ||
      !oid.test(head.sha) || !oid.test(base.sha)) throw Error('Invalid repository or PR coordinates')

  const check = {
    ...repo, name: production(matches[0]) ? 'Template contract authorization (main)' : 'Template contract authorization',
    head_sha: head.sha,
    details_url: 'https://github.com/' + slug + '/actions/runs/' + context.runId,
    status: 'completed', conclusion: 'failure'
  }
  try {
    // The compare API caps its file list at 300. Compare complete trees at the fork point instead.
    const { data } = await github.rest.repos.compareCommitsWithBasehead({
      ...repo, basehead: base.sha + '...' + head.sha, per_page: 1
    })
    const common = data.merge_base_commit?.sha
    if (!oid.test(common)) throw Error('Missing merge base')
    const before = await snapshot(github, repo, common, contract.paths)
    const after = await snapshot(github, repo, head.sha, contract.paths)
    const changes = contract.paths.filter(path => before.get(path) !== after.get(path))
    const expected = slug + '#' + number + '@' + base.sha + '..' + head.sha
    const allowed = !changes.length || authorization === expected
    check.output = {
      title: !changes.length ? 'Contract unchanged' : allowed ? 'Explicit authorization matched' : 'Explicit authorization required',
      summary: changes.length ? changes.join('\n\n') : 'No protected paths changed.'
    }
    if (!allowed) throw Error('Missing explicit authorization for ' + changes.join(', '))
    check.conclusion = 'success'
  } finally {
    await github.rest.checks.create(check)
  }
}
