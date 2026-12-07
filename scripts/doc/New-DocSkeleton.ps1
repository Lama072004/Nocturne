# Zweck: Legt einmalig die HTML-Grundgerüste in docs/html/ an (nur fehlende Dateien).
# WARUM: Einheitliches Gerüst (Navigation, Suchfeld, Hell/Dunkel) ohne externe Abhängigkeiten,
#        damit die Doku offline und von Modellen als reiner Text lesbar bleibt.
$dir = Join-Path $PSScriptRoot "../../docs/html"
New-Item -ItemType Directory -Force $dir | Out-Null
$pages = [ordered]@{
  'index'        = 'Einstieg'
  'brain'        = 'Brain (Kerngedächtnis)'
  'journal'      = 'Journal'
  'prompts'      = 'Prompts'
  'decisions'    = 'Entscheidungen'
  'problems'     = 'Probleme'
  'architecture' = 'Architektur'
  'tests'        = 'Tests'
  'reviews'      = 'Reviews'
}
$nav = ($pages.GetEnumerator() | ForEach-Object { "<a href=""$($_.Key).html"">$($_.Value)</a>" }) -join ' · '
foreach ($p in $pages.GetEnumerator()) {
  $f = Join-Path $dir "$($p.Key).html"
  if (Test-Path $f) { continue }
  $html = @"
<!doctype html>
<html lang="de">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>Nocturne · $($p.Value)</title>
<style>
:root{color-scheme:light dark;--bg:#fff;--fg:#1b1b1f;--mut:#666;--line:#ddd;--acc:#6b4bd6}
@media(prefers-color-scheme:dark){:root{--bg:#111114;--fg:#e8e8ee;--mut:#9a9aa6;--line:#2c2c34;--acc:#a58bff}}
body{background:var(--bg);color:var(--fg);font:15px/1.5 system-ui,sans-serif;max-width:900px;margin:0 auto;padding:16px}
nav{padding-bottom:8px;border-bottom:1px solid var(--line);margin-bottom:12px}a{color:var(--acc)}
.entry{border:1px solid var(--line);border-radius:8px;padding:8px 14px;margin:12px 0}
.entry h3{margin:.2em 0}time{color:var(--mut);font-size:12px}dt{font-weight:600;margin-top:6px}dd{margin-left:0}
input{width:100%;padding:8px;margin:8px 0;box-sizing:border-box}
</style>
</head>
<body>
<nav>$nav</nav>
<h1>$($p.Value)</h1>
<input id="q" placeholder="Filtern ..." oninput="for(const e of document.querySelectorAll('.entry'))e.hidden=!e.textContent.toLowerCase().includes(this.value.toLowerCase())">
<!-- ENTRIES-END -->
</body>
</html>
"@
  Set-Content $f $html -Encoding UTF8
}
