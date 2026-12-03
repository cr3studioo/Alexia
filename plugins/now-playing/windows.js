// SPDX-License-Identifier: AGPL-3.0-only
import { spawn } from 'node:child_process'
import { createInterface } from 'node:readline'

/**
 * Windows' media session, read by one PowerShell process that stays running: starting one costs
 * most of a second and the hub asks every five. Each line on its stdin is a question; each line on
 * its stdout is one JSON answer. The line's content is never used, and nothing is ever put into
 * the script.
 */
export const SCRIPT = `
$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = New-Object System.Text.UTF8Encoding $false
Add-Type -AssemblyName System.Runtime.WindowsRuntime
$null = [Windows.Media.Control.GlobalSystemMediaTransportControlsSessionManager, Windows.Media.Control, ContentType = WindowsRuntime]
$asTask = ([System.WindowsRuntimeSystemExtensions].GetMethods() | Where-Object { $_.Name -eq 'AsTask' -and $_.GetParameters().Count -eq 1 -and $_.GetParameters()[0].ParameterType.Name -eq 'IAsyncOperation\`1' })[0]
function Wait-For($operation, $type) {
  $task = $asTask.MakeGenericMethod($type).Invoke($null, @($operation))
  $null = $task.Wait(5000)
  $task.Result
}
$manager = $null
while ($null -ne [Console]::In.ReadLine()) {
  $answer = @{ status = $null }
  try {
    if ($null -eq $manager) {
      $manager = Wait-For ([Windows.Media.Control.GlobalSystemMediaTransportControlsSessionManager]::RequestAsync()) ([Windows.Media.Control.GlobalSystemMediaTransportControlsSessionManager])
    }
    $session = $manager.GetCurrentSession()
    if ($null -ne $session) {
      $media = Wait-For ($session.TryGetMediaPropertiesAsync()) ([Windows.Media.Control.GlobalSystemMediaTransportControlsSessionMediaProperties])
      $answer = @{
        status = [string]$session.GetPlaybackInfo().PlaybackStatus
        title = [string]$media.Title
        artist = [string]$media.Artist
        app = [string]$session.SourceAppUserModelId
      }
    }
  } catch {
    $manager = $null
  }
  [Console]::Out.WriteLine((ConvertTo-Json $answer -Compress))
  [Console]::Out.Flush()
}
`

const SILENT = { playing: false }

/** One JSON line from the script, as the tool's answer. Anything else means nothing is playing. */
export function parseLine(line) {
  let said
  try {
    said = JSON.parse(line.replace(/^\uFEFF/, ''))
  } catch {
    return SILENT
  }
  if (said?.status !== 'Playing') return SILENT
  const answer = { playing: true }
  for (const key of ['title', 'artist', 'app']) if (typeof said[key] === 'string' && said[key]) answer[key] = said[key]
  return answer
}

function shell() {
  const root = process.env.SystemRoot
  return root ? `${root}\\System32\\WindowsPowerShell\\v1.0\\powershell.exe` : 'powershell.exe'
}

export const ARGS = ['-NoProfile', '-NonInteractive', '-EncodedCommand', Buffer.from(SCRIPT, 'utf16le').toString('base64')]

/** `now()` asks the running helper, starting it when there is none. A silent or dead one is replaced. */
export function createWindows({ start = () => spawn(shell(), ARGS, { stdio: ['pipe', 'pipe', 'ignore'], windowsHide: true }), timeoutMs = 10_000 } = {}) {
  let helper = null
  let last = Promise.resolve()

  function launch() {
    const child = start()
    const one = { child, waiting: null }
    const gone = () => {
      if (helper === one) helper = null
      one.waiting?.(SILENT)
    }
    child.on('error', gone)
    child.on('close', gone)
    child.stdin.on('error', gone)
    createInterface({ input: child.stdout }).on('line', (line) => one.waiting?.(parseLine(line)))
    return one
  }

  function ask() {
    const one = (helper ??= launch())
    return new Promise((resolve) => {
      const done = (answer) => {
        clearTimeout(timer)
        one.waiting = null
        resolve(answer)
      }
      // A late line would be taken for the next question's answer, so the helper goes too.
      const timer = setTimeout(() => {
        if (helper === one) helper = null
        one.child.kill()
        done(SILENT)
      }, timeoutMs)
      one.waiting = done
      one.child.stdin.write('now\n')
    })
  }

  return {
    /** One question at a time: the answers carry no id. */
    now: () => (last = last.then(ask, ask)),
    stop: () => helper?.child.kill(),
  }
}
