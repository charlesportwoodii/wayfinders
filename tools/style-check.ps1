#requires -Version 7
# Style check for the rules in CLAUDE.md that a script can see.
# Usage: style-check.ps1 [paths...]   no paths checks src and tests
#        style-check.ps1 -SelfTest    runs the checker on its own fixtures
# Each finding prints as <file>:<line>: <rule-id>: <text>. Exit 1 when there is any finding.
param(
    [switch]$SelfTest,
    [Parameter(ValueFromRemainingArguments = $true)]
    [string[]]$Paths
)

$ErrorActionPreference = 'Stop'
$Root = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path -replace '\\', '/'
$RuleIds = @('one-type', 'free-fn', 'long-handler', 'inline-test', 'trailing-comment', 'tracing-macro',
    'println', 'curia-interp', 'plan-ref', 'builder', 'orphan-test')
$FixtureDir = "$Root/tools/style-check/fixtures"

# Splits each line of a Rust file into code (string contents removed, comments removed) and comment text.
function Split-Source([string[]]$Lines) {
    $inStr = $false
    $rawHashes = -1
    $block = 0
    $result = @()
    foreach ($line in $Lines) {
        $code = [System.Text.StringBuilder]::new()
        $comment = $null
        $i = 0
        $n = $line.Length
        while ($i -lt $n) {
            $c = $line[$i]
            $next = if ($i + 1 -lt $n) { $line[$i + 1] } else { [char]0 }
            if ($rawHashes -ge 0) {
                if ($c -eq '"' -and $line.Substring($i + 1).StartsWith('#' * $rawHashes)) {
                    [void]$code.Append('"')
                    $i += 1 + $rawHashes
                    $rawHashes = -1
                } else { $i++ }
                continue
            }
            if ($inStr) {
                if ($c -eq '\') { $i += 2; continue }
                if ($c -eq '"') { $inStr = $false; [void]$code.Append('"') }
                $i++
                continue
            }
            if ($block -gt 0) {
                if ($c -eq '*' -and $next -eq '/') { $block--; $i += 2 }
                elseif ($c -eq '/' -and $next -eq '*') { $block++; $i += 2 }
                else { $comment += $c; $i++ }
                continue
            }
            if ($c -eq '/' -and $next -eq '/') { $comment += $line.Substring($i + 2); break }
            if ($c -eq '/' -and $next -eq '*') { $block++; $i += 2; continue }
            if ($c -eq '"') { $inStr = $true; [void]$code.Append('"'); $i++; continue }
            if ($c -eq 'r' -and ($i -eq 0 -or $line[$i - 1] -notmatch '[A-Za-z0-9_]')) {
                $m = [regex]::Match($line.Substring($i), '^r(#*)"')
                if ($m.Success) {
                    $rawHashes = $m.Groups[1].Length
                    [void]$code.Append('"')
                    $i += $m.Length
                    continue
                }
            }
            if ($c -eq "'") {
                $m = [regex]::Match($line.Substring($i), "^'(\\[^']+|[^\\'])'")
                if ($m.Success) { [void]$code.Append("''"); $i += $m.Length; continue }
            }
            [void]$code.Append($c)
            $i++
        }
        $result += [pscustomobject]@{ Code = $code.ToString(); Comment = $comment }
    }
    return $result
}

function Test-Orphan([string]$Ctx) {
    $rel = $Ctx.Substring('tests/'.Length)
    if ($rel -match '^(support|fixtures)/' -or $rel -in @('integration.rs', 'e2e.rs') -or $rel -match '(^|/)mod\.rs$') {
        return $false
    }
    $stem = $rel -replace '\.rs$', ''
    foreach ($candidate in @("$Root/src/$stem.rs", "$Root/src/$stem", "$Root/src/$stem/mod.rs")) {
        if (Test-Path $candidate) { return $false }
    }
    return $true
}

function Test-File([string]$File) {
    $findings = [System.Collections.Generic.List[object]]::new()
    $full = (Resolve-Path $File).Path -replace '\\', '/'
    $display = if ($full.StartsWith("$Root/")) { $full.Substring($Root.Length + 1) } else { $full }
    $lines = [string[]](Get-Content -LiteralPath $File)
    $text = $lines -join "`n"

    $ctx = $display
    if ($lines.Count -gt 0 -and $lines[0] -match '^// style-fixture-path: (\S+)\s*$') { $ctx = $Matches[1] }
    $isSrc = $ctx.StartsWith('src/')
    $isTests = $ctx.StartsWith('tests/')
    $baseName = $ctx.Split('/')[-1]
    $isRoutes = $baseName -eq 'routes.rs' -and $ctx.StartsWith('src/http/')
    $isMod = $baseName -eq 'mod.rs'

    $add = { param($line, $rule, $msg) $findings.Add([pscustomobject]@{ File = $display; Line = $line; Rule = $rule; Text = $msg }) }
    $src = Split-Source $lines

    $logImport = $false
    foreach ($s in $src) { if ($s.Code -cmatch '^\s*use\s+(tracing|log)::') { $logImport = $true } }

    $types = @()
    for ($i = 0; $i -lt $src.Count; $i++) {
        $code = $src[$i].Code
        $no = $i + 1

        $m = [regex]::Match($code, '^(#\[[^\]]*\]\s*)*(pub(\([^)]*\))?\s+)?(struct|enum)\s+(\w+)')
        if ($m.Success) { $types += [pscustomobject]@{ Line = $no; Kind = $m.Groups[4].Value; Name = $m.Groups[5].Value } }

        $m = [regex]::Match($code, '^(pub(\([^)]*\))?\s+)?(const\s+)?(async\s+)?(unsafe\s+)?fn\s+(\w+)')
        if ($m.Success) {
            $name = $m.Groups[6].Value
            $allowed = $isRoutes -or $name.StartsWith('default_') -or ($ctx -eq 'src/main.rs' -and $name -eq 'main')
            $isTest = $false
            for ($j = $i - 1; $j -ge 0 -and $src[$j].Code -match '^\s*#\['; $j--) {
                if ($src[$j].Code -match '#\[(\w+::)*test\b') { $isTest = $true }
            }
            if ($isSrc -and -not $allowed -and -not $isTest) {
                & $add $no 'free-fn' "free function '$name' outside main, routes.rs and default_* serde functions"
            }
            if ($isRoutes) {
                $end = $i
                if ($code -notmatch '\}\s*$') {
                    for ($end = $i + 1; $end -lt $src.Count -and $src[$end].Code -notmatch '^\}'; $end++) { }
                }
                $len = $end - $i + 1
                if ($len -gt 20) { & $add $no 'long-handler' "route handler '$name' is $len lines, the limit is 20" }
            }
        }

        if ($isSrc -and $code -match '#\[cfg\(test\)\]') {
            & $add $no 'inline-test' 'inline #[cfg(test)] under src/, tests go in tests/'
        }
        if ($isSrc -and $code -cmatch '#\[\s*(\w+::)*test\b') {
            & $add $no 'inline-test' 'test attribute under src/, tests go in tests/'
        }
        if ($isSrc -and $code -cmatch '\b(tracing|log)::\w+!') {
            & $add $no 'tracing-macro' 'use curia:: macros, not tracing:: or log::'
        } elseif ($isSrc -and $logImport -and $code -cmatch '(?<![:\w])(trace|debug|info|warn|error)!') {
            & $add $no 'tracing-macro' 'bare logging macro, use curia:: macros'
        }
        if ($isSrc -and -not $ctx.StartsWith('src/cli/') -and $code -cmatch '\b(e?println|e?print|dbg)!') {
            & $add $no 'println' 'print!/println!/eprint!/eprintln!/dbg! outside src/cli/'
        }
        if ($isSrc -and $code -cmatch '\bfn\s+builder\s*\(') {
            & $add $no 'builder' 'no builder types, use new()'
        }
        if ($code.Trim().Length -gt 0 -and $null -ne $src[$i].Comment) {
            & $add $no 'trailing-comment' 'comment after code, put it on the line before'
        }
        $comment = $src[$i].Comment
        if ($null -ne $comment -and
            ($comment -cmatch 'Task \d|Step \d|§' -or $comment -match 'per the (plan|spec)')) {
            & $add $no 'plan-ref' 'comment references a plan, spec, task or step'
        }
    }

    if ($isMod) {
        $structs = @($types | Where-Object { $_.Kind -eq 'struct' })
        if ($structs.Count -gt 1) {
            & $add $structs[1].Line 'one-type' "mod.rs holds $($structs.Count) structs, the limit is one struct plus enums"
        }
    } elseif ($types.Count -gt 1) {
        & $add $types[1].Line 'one-type' "file holds $($types.Count) types ($(($types | ForEach-Object { $_.Name }) -join ', ')), one per file"
    }

    foreach ($m in [regex]::Matches($text, 'curia::\w+!\(\s*"(?:[^"\\]|\\.)*\{(?:[^"\\]|\\.)*"\s*,?\s*\)')) {
        $no = ($text.Substring(0, $m.Index) -split "`n").Count
        & $add $no 'curia-interp' 'one-argument curia macro with { in the text logs it literally, use fields'
    }

    if ($isTests -and (Test-Orphan $ctx)) {
        & $add 1 'orphan-test' 'no matching file or folder under src/ for this test file'
    }
    return $findings
}

function Get-RustFiles([string[]]$Targets) {
    foreach ($t in $Targets) {
        if (-not (Test-Path -LiteralPath $t)) { throw "path not found: $t" }
        if (Test-Path -LiteralPath $t -PathType Container) {
            Get-ChildItem -LiteralPath $t -Recurse -File -Filter '*.rs' | Sort-Object FullName | ForEach-Object { $_.FullName }
        } else {
            (Resolve-Path -LiteralPath $t).Path
        }
    }
}

function Write-Findings($Findings) {
    foreach ($f in $Findings) { Write-Output "$($f.File):$($f.Line): $($f.Rule): $($f.Text)" }
}

function Invoke-SelfTest {
    $failures = @()
    $seen = @{}
    foreach ($file in Get-RustFiles "$FixtureDir/bad") {
        $expected = ([System.IO.Path]::GetFileNameWithoutExtension($file) -split '__')[0]
        $found = @(Test-File $file)
        foreach ($f in $found) { $seen[$f.Rule] = $true }
        $rules = @($found | ForEach-Object { $_.Rule } | Sort-Object -Unique)
        if ($rules.Count -ne 1 -or $rules[0] -ne $expected) {
            $failures += "bad/$expected.rs: expected only '$expected', got '$($rules -join ', ')'"
        }
    }
    foreach ($id in $RuleIds) {
        if (-not $seen.ContainsKey($id)) { $failures += "rule '$id' was not reported by any bad fixture" }
    }
    $good = @(foreach ($file in Get-RustFiles "$FixtureDir/good") { Test-File $file })
    foreach ($f in $good) { $failures += "good fixture finding: $($f.File):$($f.Line): $($f.Rule): $($f.Text)" }

    if ($failures.Count -gt 0) {
        $failures | ForEach-Object { Write-Output "FAIL: $_" }
        Write-Output 'style-selftest: FAIL'
        exit 1
    }
    Write-Output "style-selftest: bad fixtures reported all $($RuleIds.Count) rules, good fixtures are clean"
    Write-Output 'style-selftest: PASS'
    exit 0
}

if ($SelfTest) { Invoke-SelfTest }

$targets = if ($Paths -and $Paths.Count -gt 0) { $Paths } else { @("$Root/src", "$Root/tests") | Where-Object { Test-Path $_ } }
$all = @(foreach ($file in Get-RustFiles $targets) { Test-File $file })
$sorted = $all | Sort-Object File, Line
Write-Findings $sorted
if ($all.Count -gt 0) { exit 1 }
exit 0
