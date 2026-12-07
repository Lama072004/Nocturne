# „Dein Jahr in Klang“ – Umsetzungsliste

Jahresrückblick nach dem Vorbild von Spotify Wrapped. **Umgesetzt am 06.12.2026, Stand 07.12.2026** (Rust-, Dart- und Kotlin-Tests grün; im Emulator mit Testdaten angesehen, T-0002, aber nicht in allen Varianten).

Code: `rust/src/core/wrapped.rs` (Rechnung, Regeln, Tests), `rust/src/api/wrapped.rs` (Schnittstelle), `lib/ui/screens/wrapped_screen.dart` (Story-Player), `lib/ui/widgets/wrapped_cards.dart` (Karten), `lib/wrapped/wrapped_logic.dart`, `lib/l10n/wrapped_l10n.dart`. Datenbank: eingeführt mit Schema v3, heute v5 (`rust/src/core/db.rs`).

## Festgelegt (Nutzer)

- Gezählt wird vom 1. Januar bis Mitte Dezember.
- Auch während des Jahres abrufbar: 1. Januar bis zum Zeitpunkt des Aufrufs.

## Annahmen (gelten, wenn der Nutzer nichts anderes sagt)

- Stichtag 15. Dezember einschließlich, danach steht der Rückblick fest.
- Name „Dein Jahr in Klang“ / „Your Year in Sound“.
- Ein Titel zählt ab mehr als 30 Sekunden Hörzeit.
- Es zählt nur, was in Nocturne gehört wurde.

## 1. Datengrundlage

- [x] Dienst (`PlaybackService`) meldet schon ab >30 s; die Datenbank speichert jede dieser Wiedergaben.
- [x] Bisherige Statistik und Scrobbling behalten ihre Regel (halbe Länge oder 4 Minuten): Spalte oder Filter, der beides trennt. Datenbank-Migration (Schema v3).
- [x] Genre und Erscheinungsjahr je Wiedergabe auswertbar machen (stehen heute nur im gespeicherten Titel-JSON).
- [x] Verlauf wird nie automatisch gekürzt (prüfen).

## 2. Berechnung (Rust, mit Tests)

- [x] Zeitraum: Jahresanfang bis jetzt bzw. bis 15.12., in Ortszeit.
- [x] Minuten gesamt, stärkster Tag, stärkster Monat
- [x] Top 5 / Top 100 Titel (nach Anzahl), Top Künstler, Alben, Genres
- [x] Top-5-Künstler Monat für Monat
- [x] Neu entdeckte Künstler, längste Tagesserie
- [x] Radio: Karte „Dein meistgehörter Sender“ mit Hörzeit (h/min) und Radio-Zeit gesamt; **nur, wenn im Zeitraum Radio gehört wurde**, sonst entfällt die Karte. Radio-Zeit zählt nicht in die Musik-Minuten und die Top-Listen. Dafür die Hörzeit je Sender mit Datum speichern. (Der Wiedergabe-Dienst schreibt die Hörzeit seit ROADMAP 2b in `radio_listens`; mit echtem Sender nicht erprobt.)
- [x] Hör-Alter aus den Erscheinungsjahren
- [x] Hörertyp mit eigenen Regeln (z. B. Nachteule, Album-Hörer, Entdecker, Wiederholer)
- [x] Ergebnis nach dem Stichtag speichern, damit frühere Jahre abrufbar bleiben
- [x] Verhalten bei wenig Daten (Mindestmenge, ehrlicher Hinweis)

## 3. Oberfläche

- [x] Vollbild-Karten zum Durchtippen mit Fortschrittsbalken, Halten pausiert
- [x] Eine Karte je Thema, Quiz „Was war dein Top-Song?“
- [x] Eigene Gestaltung (nicht die von Spotify), deutsch und englisch
- [x] Animationen nur, solange die Karte sichtbar ist (Akku)
- [x] Einstieg: Profil/Statistik jederzeit; ab Mitte Dezember Karte auf der Startseite

## 4. Teilen und Playlist

- [x] Zusammenfassung als Bild erzeugen und über das Android-Teilen-Menü weitergeben
- [x] Top 100 als Playlist abspielen bzw. auf dem Server speichern

## 5. Prüfen

- [x] Rust-Tests: Zeitraumgrenzen, Zählregel, Gleichstände, leeres Jahr
- [ ] Emulator mit erzeugten Testdaten über mehrere Monate, kleiner Bildschirm, helles und dunkles Design (Testdaten: im Debug-Build im Rückblick oben das Käfer-Symbol › „Testdaten erzeugen (14 Monate)“; „Testdaten entfernen“ löscht sie wieder. Karten auf 360×640 dp hell/dunkel per Widget-Test geprüft. Im Emulator lief der Rückblick (T-0002); kleiner Bildschirm und beide Designs sind dort nicht protokolliert, deshalb offen.)
- [x] `docs/SPEC.md` und `docs/STATUS.md` ergänzen

## Regeln (stehen auch im Code, `core/wrapped.rs`)

- Zählregel: Wiedergabe über 30 s (Dienst meldet > 30 000 ms; gespeichert in ganzen Sekunden, `>= 30`).
- `plays.counted` = Scrobble-Regel (halbe Länge oder 4 Min.), entschieden in Rust (`db::counts_as_scrobble`). Statistik, Verlauf, Smart-Playlists, Android-Auto-„Zuletzt gehört“ und Scrobbling sehen nur `counted = 1`.
- Mindestmenge: 25 Titel an 3 Tagen, sonst ehrlicher Hinweis statt Ranglisten.
- Gleichstände: mehr Wiedergaben > mehr Hörzeit > Name A–Z; Tage/Monate/Serien: der frühere.
- Hör-Alter: Rückblick-Jahr − Median der Erscheinungsjahre + 20 (ab 10 Wiedergaben mit Jahr).
- Hörertyp: Nachteule ≥ 30 % zwischen 22 und 5 Uhr; Album-Mensch ≥ 50 % in Folgen von ≥ 4 Titeln desselben Albums; Entdecker ≥ 80 % verschiedene Titel; Wiederholer ≥ 60 % Wiederholungen; höchste Punktzahl (Wert ÷ Schwelle) ab 1 gewinnt, sonst Allrounder.
- Zeitzone: Dart schickt alle Sommerzeit-Wechsel der Gerätezeitzone mit (nicht nur den heutigen Versatz).
- Gespeichert wird nach dem Stichtag beim ersten Öffnen (nur wenn es etwas zu zeigen gibt); danach unverändert.

## Nicht vorgesehen

Vergleich mit Freunden und Fan-Rangliste (dafür bräuchte es Daten anderer Personen).
