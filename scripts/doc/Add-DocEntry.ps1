# Zweck: Schreibt einen neuen Eintrag in eine Datei von docs/html/ (Projekt-Gedächtnis).
# WARUM: Einträge sind append-only mit stabiler ID und echtem Zeitstempel, damit spätere
#        Sitzungen (und Modelle) gezielt per ID nachschlagen können.
# Aufruf: pwsh/powershell scripts/doc/Add-DocEntry.ps1 -Kind journal -Title "..." -BodyHtml "<p>...</p>"
param(
  [Parameter(Mandatory)][ValidateSet('journal','prompts','decisions','problems','tests','reviews')][string]$Kind,
  [Parameter(Mandatory)][string]$Title,
  [Parameter(Mandatory)][string]$BodyHtml,
  [string]$Status = 'offen',
  [string]$Refs = ''
)
$map = @{ journal='J'; prompts='PR'; decisions='D'; problems='P'; tests='T'; reviews='R' }
$file = Join-Path $PSScriptRoot "../../docs/html/$Kind.html"
$html = Get-Content $file -Raw -Encoding UTF8
$n = ([regex]::Matches($html, 'class="entry ')).Count + 1
$pad = if ($Kind -in 'journal','prompts','tests') { 4 } else { 3 }
$id = '{0}-{1}' -f $map[$Kind], $n.ToString().PadLeft($pad,'0')
$ts = Get-Date -Format 'yyyy-MM-ddTHH:mm:sszzz'
$titleEnc = [System.Net.WebUtility]::HtmlEncode($Title)
$tsText = $ts.Replace('T',' ')
$entry = @"
<article id="$id" class="entry $Kind" data-type="$Kind" data-status="$Status" data-time="$ts" data-refs="$Refs">
  <h3>$id · $titleEnc</h3>
  <time datetime="$ts">$tsText</time>
  $BodyHtml
</article>
<!-- ENTRIES-END -->
"@
# String.Replace statt -replace: der Eintrag darf Sonderzeichen ($, \) enthalten.
$html = $html.Replace('<!-- ENTRIES-END -->', $entry)
Set-Content $file $html -Encoding UTF8
Write-Output $id
