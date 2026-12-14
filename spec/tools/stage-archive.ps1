#requires -Version 7
<#
    Stages the release archive.

    Two callers, one definition: the release job runs this to build what gets published, and CI runs it on every push
    with `-FakeExes` to prove that the archive stages, that every relative link inside it resolves, and that the zip is
    written — without waiting for a tag. That is not tidiness. The 2.2.3 and 2.2.4 releases both failed inside a
    packaging step that only ran on a tag, and the third version would have failed the same way; a packaging step nobody
    exercises is a packaging step that is broken.

    Lesson paid for twice: `Compress-Archive -Path dist/*` is not usable here. With `spec/` and `notes/` in the tree it
    resolved an entry to `D:\spec`, which exists nowhere, and threw. The .NET zip API takes a directory and does the
    obvious thing, and it behaves the same on Windows and Linux.
#>
param(
    # Where the staged tree goes, relative to the repository root.
    [string]$Dist = 'dist',
    # Where the built programs are. CI passes -FakeExes instead, because CI does not build the Windows programs.
    [string]$From = 'target/release',
    # Put empty files where the programs would be, so the staging and the link check can run on Linux.
    [switch]$FakeExes,
    [string]$Name = 'proxtrace-x86_64-pc-windows-msvc'
)

$ErrorActionPreference = 'Stop'
$root = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path
Set-Location $root

if (Test-Path $Dist) { Remove-Item -Recurse -Force $Dist }
New-Item -ItemType Directory -Force $Dist | Out-Null

$tools = @('px-find', 'px-edit', 'px-run', 'px-pwsh', 'px-shot', 'px-pull', 'px-push')

if ($FakeExes) {
    New-Item -ItemType File -Force (Join-Path $Dist 'proxtrace.exe') | Out-Null
    foreach ($tool in $tools) { New-Item -ItemType File -Force (Join-Path $Dist "$tool.exe") | Out-Null }
    Write-Host "staged with placeholder programs: this run checks the archive, not the build"
} else {
    Copy-Item (Join-Path $From 'proxtrace.exe') $Dist
    # The tool pack, beside the program. Each is a separate program on purpose: approving a tool approves one program,
    # and a single binary that could act as all seven would mean approving `pwsh` by approving `edit`.
    foreach ($tool in $tools) { Copy-Item (Join-Path $From "$tool.exe") $Dist }
}

# Complete Windows builds include the runtime, never a dependency on system Python.
if (-not $FakeExes) {
    $runtime = 'target/multi-runtime/proxtrace-multi'
    if (-not (Test-Path (Join-Path $runtime 'proxtrace-multi.exe'))) {
        throw 'Missing autonomous multi-agent runtime. Run spec/tools/build-multi.ps1 before packaging.'
    }
    Copy-Item -Recurse $runtime (Join-Path $Dist 'multi-agent')
}

# The agent's side, in the same archive: a working client, so connecting is a command rather than an essay. `proxtrace
# guide` explains the same protocol in prose, and the two name each other.
foreach ($client in @('proxtrace_agent.py', 'proxtrace_multi.py', 'proxtrace_harness.py', 'requirements-multi.txt')) {
    Copy-Item (Join-Path 'clients' $client) $Dist
}
# Optional browser source only: never bundle node_modules, caches, browser profiles or binaries.
$browserDist = Join-Path $Dist 'integrations/browser'
New-Item -ItemType Directory -Force $browserDist | Out-Null
foreach ($file in @('mission.mjs', 'mission.test.mjs', 'package.json', 'package-lock.json')) {
    Copy-Item (Join-Path 'integrations/browser' $file) $browserDist
}

# The documents, in the download as well as in the repository. Somebody whose antivirus lit up should not have to find
# the source to read what this program does with their machine.
Copy-Item -Recurse 'docs' (Join-Path $Dist 'docs')
foreach ($page in @('README.md', 'SECURITY.md', 'TRADEMARK.md', 'CONTRIBUTING.md', 'CODE_OF_CONDUCT.md', 'LICENSE-MIT', 'LICENSE-APACHE')) {
    Copy-Item $page $Dist
}

# The spec and the working record travel too, because the README points at both and because the reasoning is the
# argument: somebody checking a claim about the folder line should be able to read the section that decided it without
# cloning anything. They are text, and they cost about 150 KB zipped.
Copy-Item -Recurse 'assets' (Join-Path $Dist 'assets')
Copy-Item -Recurse 'spec' (Join-Path $Dist 'spec')
Copy-Item -Recurse 'notes' (Join-Path $Dist 'notes')

# The archive is a document, so it has to stand alone: every relative link inside it resolves, or this fails.
# Code spans and fenced blocks are stripped first, because a document about links contains something that looks like one
# — a false positive that cost a release (O-35).
$staged = (Resolve-Path $Dist).Path
$broken = @()
$scanned = 0
Get-ChildItem $Dist -Recurse -Filter *.md | ForEach-Object {
    $scanned++
    $here = $_.DirectoryName
    $label = $_.FullName.Substring($staged.Length)
    $text = Get-Content $_.FullName -Raw
    $text = [regex]::Replace($text, '(?s)```.*?```', '')
    $text = [regex]::Replace($text, '`[^`]*`', '')
    foreach ($m in [regex]::Matches($text, '\]\(([^)]+)\)')) {
        $target = $m.Groups[1].Value
        if ($target -match '^(https?:|mailto:|#)' -or -not $target) { continue }
        $file = $target.Split('#')[0]
        if ($file -and -not (Test-Path (Join-Path $here $file))) { $broken += "$label -> $target" }
    }
}
if ($broken.Count -gt 0) {
    $broken | ForEach-Object { Write-Host "broken link: $_" }
    throw "$($broken.Count) link(s) in the archive go nowhere"
}
Write-Host "every relative link in $scanned markdown files resolves"

$zip = Join-Path $root "$Name.zip"
if (Test-Path $zip) { Remove-Item $zip -Force }
[System.IO.Compression.ZipFile]::CreateFromDirectory(
    $staged,
    $zip,
    [System.IO.Compression.CompressionLevel]::Optimal,
    $false
)

# A hash beside the archive, so anybody can pin what they downloaded without a second tool. It is not a signature, and
# the release notes say so.
$hash = (Get-FileHash $zip -Algorithm SHA256).Hash.ToLower()
"$hash  $Name.zip" | Out-File -Encoding ascii (Join-Path $root "$Name.zip.sha256")
Write-Host "archive: $Name.zip, $((Get-Item $zip).Length) bytes, $hash"
