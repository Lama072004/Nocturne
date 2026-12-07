# Docs-Wegweiser

Nocturne ist ein Musik-Client für Navidrome, Jellyfin, Emby und Plex (Flutter + Rust + Kotlin). Diese Ordner halten Ziel, Stand und das Projekt-Gedächtnis fest.

| Frage | Wo |
|---|---|
| Was soll die App können? | `SPEC.md` |
| Was ist gebaut, getestet, offen? | `STATUS.md` |
| Welche Funktionen kommen als Nächstes? | `ROADMAP.md`, `WRAPPED.md` |
| Welches Modell macht was? | `HARNESS.md` |
| Kernfakten, aktive Entscheidungen, offene Probleme | `html/brain.html` |
| Warum wurde X entschieden? | `html/decisions.html#D-001` |
| Was ging schief, wie gelöst? | `html/problems.html#P-001` |
| Was wurde wann getan? | `html/journal.html` |
| Was hat der Nutzer wörtlich gewünscht? | `html/prompts.html` |
| Testläufe mit kritischer Bewertung | `html/tests.html` |
| Experten-Reviews | `html/reviews.html` |

## Aufbau der HTML-Doku

`docs/html/` enthält je Thema eine Datei. Jeder Eintrag ist ein `<article>` mit stabiler ID (`J-0001` Journal, `PR-0001` Prompts, `D-001` Entscheidungen, `P-001` Probleme, `T-0001` Tests, `R-001` Reviews, `F-001` Fakten im Brain), Zeitstempel und `data-refs`. Einträge werden nie gelöscht, nur als `ersetzt` markiert.

## Neuen Eintrag hinzufügen

```powershell
powershell -NoProfile -File scripts/doc/Add-DocEntry.ps1 -Kind journal -Title "..." -BodyHtml "<p>...</p>"
```

Fehlende Dateien legt `scripts/doc/New-DocSkeleton.ps1` an.

## Für Sprachmodelle

Erst `html/brain.html` lesen, dann die letzten Journal-Einträge, dann gezielt per ID nachschlagen. Behauptungen über das Projekt nur machen, wenn sie im Brain stehen oder im Code geprüft wurden.
