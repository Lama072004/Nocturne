# Zweck: Führt alle automatischen Prüfungen aus (Rust, Dart-Analyse, Dart-Tests, Kotlin).
# WARUM: Ein Befehl vor jeder Übergabe; Exit-Code != 0, sobald etwas fehlschlägt.
# Aufruf: powershell -NoProfile -File scripts/test/run-all.ps1
$root = Resolve-Path (Join-Path $PSScriptRoot '../..')
# Gradle unter Windows: ohne diese Variable "Unable to establish loopback connection" (siehe CLAUDE.md).
$env:JAVA_TOOL_OPTIONS = '-Djdk.net.unixdomain.tmpdir=D:/tmp_gradle'
$jdk = 'C:\Program Files\Eclipse Adoptium\jdk-21.0.13.9-hotspot'
if (Test-Path $jdk) { $env:JAVA_HOME = $jdk }

$steps = @(
  @{ Name = 'cargo test';      Dir = 'rust';    Cmd = { cargo test } },
  @{ Name = 'flutter analyze'; Dir = '.';       Cmd = { flutter analyze } },
  @{ Name = 'flutter test';    Dir = '.';       Cmd = { flutter test } },
  @{ Name = 'kotlin tests';    Dir = 'android'; Cmd = { .\gradlew.bat :app:testDebugUnitTest } }
)
$failed = @()
foreach ($s in $steps) {
  Write-Host "=== $($s.Name) ==="
  Push-Location (Join-Path $root $s.Dir)
  & $s.Cmd
  if ($LASTEXITCODE -ne 0) { $failed += $s.Name }
  Pop-Location
}
if ($failed.Count) { Write-Host "FEHLGESCHLAGEN: $($failed -join ', ')"; exit 1 }
Write-Host 'ALLE PRUEFUNGEN BESTANDEN'
