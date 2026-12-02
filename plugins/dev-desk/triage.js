// SPDX-License-Identifier: AGPL-3.0-only
import { checkNumber, checkRepo, gh as realGh } from './github.js'

/** What on GitHub needs the owner, and the preview links of a pull request. */

const HOSTS = ['.vercel.app', '.netlify.app', '.pages.dev']
const BAD = new Set(['FAILURE', 'TIMED_OUT', 'STARTUP_FAILURE', 'ERROR'])

export async function reviewRequests({ gh = realGh } = {}) {
  const rows = await gh(['search', 'prs', '--review-requested=@me', '--state=open', '--json', 'number,title,url,repository'])
  return (rows ?? []).map((r) => ({ repo: r.repository.nameWithOwner, number: r.number, title: r.title, url: r.url }))
}

/** Check runs and commit statuses, as `{ name, result }`. */
export const checks = (rollup) =>
  (rollup ?? []).map((c) => ({ name: c.name ?? c.context, result: c.conclusion || c.state || c.status }))

/** Review requests, others' open issues, and the owner's pull requests with a failing check. */
export async function queue(repos, me, { gh = realGh } = {}) {
  const out = { reviews: await reviewRequests({ gh }), issues: [], prs: [] }
  for (const repo of repos) {
    checkRepo(repo)
    // A repository with issues switched off refuses the list.
    const issues = await gh([
      'issue', 'list', '-R', repo, '--state', 'open', '--limit', '20',
      '--json', 'number,title,body,url,author,labels,createdAt',
    ]).catch(() => [])
    for (const i of issues ?? []) {
      if (i.author?.login === me) continue
      out.issues.push({
        repo,
        number: i.number,
        title: i.title,
        body: String(i.body ?? '').slice(0, 500),
        url: i.url,
        labels: (i.labels ?? []).map((l) => l.name),
        at: i.createdAt,
      })
    }
    const prs = await gh([
      'pr', 'list', '-R', repo, '--author', '@me', '--state', 'open', '--json', 'number,title,url,statusCheckRollup',
    ]).catch(() => [])
    for (const p of prs ?? []) {
      const failing = checks(p.statusCheckRollup)
        .filter((c) => BAD.has(c.result))
        .map((c) => c.name)
      if (failing.length) out.prs.push({ repo, number: p.number, title: p.title, url: p.url, failing })
    }
  }
  return out
}

/** An https address, or null. `hosts` limits it to the preview services. */
function https(text, hosts) {
  try {
    const url = new URL(text)
    if (url.protocol !== 'https:' || url.username || url.password) return null
    return !hosts || hosts.some((h) => url.hostname.endsWith(h)) ? url.href : null
  } catch {
    return null
  }
}

/** Preview addresses of `{ repo, number, headRefOid? }`: its deployments, then bot comments. */
export async function previews(pr, { gh = realGh } = {}) {
  const repo = checkRepo(pr.repo)
  const number = checkNumber(pr.number)
  const sha = pr.headRefOid ?? (await gh(['pr', 'view', number, '-R', repo, '--json', 'headRefOid']))?.headRefOid
  const found = new Set()
  if (/^[0-9a-f]{7,64}$/i.test(String(sha))) {
    const deployments = await gh(['api', `repos/${repo}/deployments?sha=${sha}&per_page=10`])
    for (const d of deployments ?? []) {
      const statuses = await gh(['api', `repos/${repo}/deployments/${checkNumber(d.id)}/statuses`])
      // Newest first.
      const url = https((statuses ?? []).find((s) => s.environment_url)?.environment_url)
      if (url) found.add(url)
    }
  }
  const comments = await gh(['api', `repos/${repo}/issues/${number}/comments?per_page=100`])
  for (const c of comments ?? []) {
    if (c.user?.type !== 'Bot') continue
    for (const [raw] of String(c.body).matchAll(/https:\/\/[^\s<>()[\]"'`|]+/g)) {
      const url = https(raw.replace(/[.,;:!*]+$/, ''), HOSTS)
      if (url) found.add(url)
    }
  }
  return [...found]
}
