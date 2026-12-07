# Nächste Funktionen

**Status: Punkte 1–13 sind im Code umgesetzt (Stand 07.12.2026), aber nur teilweise im Betrieb erprobt.** Ein Häkchen heißt „im Code vorhanden“, nicht „getestet“. Was getestet ist, steht in [STATUS.md](STATUS.md).

## Abweichungen vom Plan

- Pins gibt es zusätzlich für Smart-Playlists.
- „Lange nicht gehört“: ab 120 Tagen Verlauf; Alben mit mindestens 6 Wiedergaben an 2 Tagen und 90 Tagen Pause.
- Neue Abhängigkeit für HLS-Sender: `media3-exoplayer-hls`.

## 1. Playlists bearbeiten

- [x] Titel entfernen (mit „Rückgängig“)
- [x] Titel per Ziehen umsortieren
- [x] Umbenennen und löschen (Löschen mit Rückfrage)
- [x] Je Server-Art umsetzen (Subsonic/Navidrome, Jellyfin, Emby, Plex); schreibgeschützte Playlists erkennen
  - Vermerk: am Server bestätigt nur mit Navidrome (Demo); Jellyfin und Plex nur mit nachgebauten Antworten, Emby völlig ungetestet.
- [x] Offline: Bearbeiten sperren, mit Hinweis
- [x] Heruntergeladene und vorgemerkte Playlists danach abgleichen
  - Vermerk: der Abgleich lädt Fehlendes nach, löscht aber keine entfernten Downloads.

## 2. Radio und Autoplay (wie Feishin)

Vorbild laut Quelltext von Feishin (Zweig `development`, `use-auto-dj.ts`, `auto-dj-songs.ts`, `settings.store.ts`).

**Radio** (Menüeintrag bei Titel, Album, Künstler)
- [x] 20 ähnliche Titel vom Server als Warteschlange
  - Vermerk: kann der Server nichts Ähnliches liefern (Plex, offline), kommt ein benannter Ersatz (Genre, Künstler, Zufall).

**Autoplay** (Einstellungen)
- [x] Standard: aus
- [x] Auslöser: der letzte Titel der Warteschlange läuft
- [x] Hängt 5 Titel (einstellbar) oder ganze Alben an
- [x] Strategie: „ähnlich“ oder „zufällig aus der Bibliothek“
- [x] Reihenfolge bei „ähnlich“: ähnliche Titel des Servers, sonst gleiches Genre, dann gleicher Album-Künstler, dann Zufall
- [x] Schalter „Doppelte erlauben“ (Standard aus) und „Nur ähnliche“

**Für Nocturne zusätzlich**
- [x] Logik in Rust; läuft auch, wenn die App geschlossen ist (Wiedergabe-Dienst)
  - Vermerk: ausgelöst wird nur im Wiedergabe-Dienst (D-004).
- [x] Nicht bei „Wiederholen“; offline nur aus den Downloads
- [x] „Nur ähnliche“ soll wirklich nur ähnliche liefern (Feishin weicht bei null Treffern trotzdem aus)
- [ ] Prüfen, was die Server liefern (Navidrome braucht für „ähnlich“ vermutlich einen externen Dienst oder ein Plugin)
  - Vermerk: nicht abschließend geklärt; Titel-Radio und Autoplay liefen im Emulator gegen den Demo-Server (T-0002).

## 2b. Radiosender aus Navidrome

Sender, die in Navidrome eingetragen sind, in Nocturne anzeigen und abspielen.

- [x] Liste über Subsonic `getInternetRadioStations`
- [x] Eigener Bereich „Radiosender“ in der Bibliothek; ausblenden, wenn der Server keine hat oder es nicht kann
- [x] Abspielen als Live-Stream: kein Spulen, keine Länge, kein Download, kein Crossfade; zählt nicht in Titel-Statistik und Scrobbling (nur die eigene Hörzeit je Sender, siehe unten; im Jahresrückblick als eigene Karte)
  - Vermerk: ein Sender kommt nie in die Warteschlange (D-005). Radiosender sind nie im Betrieb erprobt worden (Demo hat keine).
- [x] Titelangaben des Senders anzeigen, wenn der Stream sie mitschickt (ICY)
- [x] Auch Stream-Adressen als Wiedergabeliste (`.m3u`, `.pls`) und HLS behandeln
- [x] Im Inhaltsbaum für Android Auto anbieten
- [x] Sender in Nocturne anlegen; sie werden in Navidrome gespeichert (`createInternetRadioStation`): Name, Stream-Adresse, optional Webseite
- [x] Ändern und Löschen (`updateInternetRadioStation`, `deleteInternetRadioStation`), Löschen mit Rückfrage
- [x] Navidrome erlaubt das vermutlich nur Admin-Konten (prüfen): Knöpfe sonst ausblenden bzw. klare Meldung
  - Vermerk: Knöpfe erscheinen nur für Konten, die ändern dürfen; mit einem echten Admin-Konto nicht erprobt.
- [x] Adresse vor dem Speichern prüfen (spielt sie?)
  - Vermerk: bei erreichbar aussehender, aber nicht bestätigter Adresse kann trotzdem gespeichert werden (nur ungültige Adressen nicht).
- [x] Hörzeit je Sender messen und als Stunden/Minuten anzeigen (nur Dauer, keine Wiedergabezahl); gezählt im Wiedergabe-Dienst, nur solange wirklich Ton läuft, eigene Tabelle, getrennt von der Titel-Statistik; kurze Zeiten als „x min“, ab 60 Minuten „x h y min“
  - Vermerk: ohne Timer; bei hartem Prozessende geht der laufende Abschnitt verloren (D-005).
- [x] Anzeige beim Sender und in der Statistik (Zeitraum wählbar)
- [x] Offline ausgrauen

## 3. Geräteübergreifend weitermachen

- [x] Warteschlange, aktueller Titel und Position auf dem Server speichern (Subsonic `savePlayQueue` / `getPlayQueue`)
- [x] Speichern bei Pause, Titelwechsel und Verlassen, kein Timer (Akku)
  - Vermerk: gespeichert wird erst, nachdem in der Sitzung wirklich Musik lief; während der Wiedergabe steht am Server die letzte Pause bzw. der letzte Titelwechsel.
- [x] Beim Öffnen anbieten: „Auf anderem Gerät weiterhören?“ – nie ungefragt überschreiben
  - Vermerk: im Emulator nur das Angebot gesehen, nicht übernommen (T-0003).
- [x] Jellyfin, Emby, Plex: prüfen, was möglich ist; sonst ehrlich als nicht unterstützt anzeigen
  - Vermerk: nur Subsonic-Server; sonst zeigen die Einstellungen „nicht unterstützt“.
- [x] Keine Fernsteuerung anderer Geräte

## 4. Titel bewerten und Favoriten

Favoriten (Herz) für Titel, Alben und Künstler **gibt es schon**.
- [x] 1–5 Sterne setzen und entfernen: Titel-Menü und Player
- [x] Auch für Alben und Künstler, wo der Server es kann
- [x] Offline gesetzte Bewertungen und Favoriten nachreichen (bei Favoriten den heutigen Stand prüfen)
- [x] „Bewerten“ als wählbare Wischaktion
- [x] Smart-Playlists nutzen die neuen Bewertungen

## 5. Jahresrückblick „Dein Jahr in Klang“

Eigene Liste: [WRAPPED.md](WRAPPED.md)

## 6. Wachstum der Bibliothek (Graph)

Zeigt, wie die gesamte Musiksammlung auf dem Server mit der Zeit wächst.

- [x] In den Einstellungen als aufklappbarer Bereich („Dropdown“), standardmäßig zu; berechnet wird erst beim Aufklappen
- [x] Kurve der Gesamtzahl über die Zeit
- [x] Auswahl im Dropdown: Titel / Alben / Künstler und Zeitraum (1 Jahr, alles)
- [x] Datenquelle: Hinzugefügt-Datum des Servers (Subsonic `created`, je Server-Art prüfen), damit der Graph auch rückwirkend gefüllt ist; aus der lokalen Bibliothekskopie, offline nutzbar
- [x] Grenze: Gelöschte Musik taucht rückwirkend nicht auf; nach einem Neuaufbau des Servers können die Daten neu beginnen

## 7. Sichern und Wiederherstellen

**Beim ersten Start (festgelegt vom Nutzer)**
- [x] Option „Automatisches Backup“ mit Auswahl des Speicherorts (Ordner)
- [x] Wiederherstellen aus einem Backup in diesem Ordner
- [x] Überspringbar; später in den Einstellungen änderbar

**Inhalt**
- [x] Hörverlauf, Radio-Hörzeiten, gespeicherte Jahresrückblicke, Einstellungen, Themes, Wischgesten, EQ-Profile, Smart-Playlists
- [x] Nicht enthalten: Downloads und Cache (kommen vom Server)
- [x] Passwort/Anmeldedaten standardmäßig nicht enthalten; nach dem Wiederherstellen neu anmelden (Annahme)

**Technik**
- [x] Ordnerauswahl über Android (Storage Access Framework) mit dauerhafter Berechtigung; der Ordner liegt außerhalb der App und übersteht die Deinstallation
- [ ] Auch ein Ordner eines Cloud-Anbieters, wenn dessen App das anbietet (prüfen)
  - Vermerk: nicht geprüft; der Ordner wird über die Systemauswahl gewählt.
- [x] Nach einer Neuinstallation muss der Ordner einmal neu ausgewählt werden (Android vergisst die Berechtigung)
  - Vermerk: Verhalten von Android, nicht mit Neuinstallation nachgestellt; die Frage beim ersten Start deckt den Ablauf ab.
- [x] Automatisch höchstens einmal täglich und nur bei Änderungen, vom System geplant (Akku); zusätzlich „Jetzt sichern“
  - Vermerk: Android-JobScheduler statt WorkManager (D-006); der Tagesauftrag ist nicht erprobt.
- [x] Die letzten Stände behalten (z. B. 5); Datei mit Versionsnummer, ältere Backups bleiben lesbar
- [x] Erst vollständig schreiben, dann ersetzen, damit ein Abbruch nichts zerstört
- [x] Anzeige „Letztes Backup“ und Hinweis, wenn es fehlschlägt (Ordner weg, kein Platz)
- [x] Wiederherstellen auch aus den Einstellungen, mit Rückfrage vor dem Überschreiben

## 8. „Lange nicht gehört“

- [x] Bereich auf der Startseite: Alben, die früher oft gehört wurden und seit Monaten nicht mehr (aus dem lokalen Verlauf, kein Mix)
- [x] Ausblenden, solange der Verlauf dafür nicht reicht

## 9. Songtexte offline

- [x] Beim Download die Songtexte mitspeichern, wenn der Server welche liefert (mit Zeitstempeln, falls vorhanden)
  - Vermerk: offline nie mit echtem Text erprobt (kein Demo-Titel mit Text).
- [x] Offline anzeigen; mit dem Download wieder löschen; für schon vorhandene Downloads nachholen

## 10. Besseres Shuffle

- [x] Kürzlich Gehörtes kommt seltener bzw. später dran
- [x] Derselbe Künstler (und dasselbe Album) nicht direkt hintereinander, soweit die Auswahl das zulässt
- [x] Jeder Titel kommt einmal, bevor sich etwas wiederholt
- [x] Eigene „Zur Warteschlange“-Einträge bleiben unangetastet
- [x] Logik in Rust mit Tests

## 11. Anpinnen in der Bibliothek

- [x] Playlists, Alben und Künstler oben anpinnen und lösen (Menü, wählbare Wischaktion)
- [x] Bis zu 20 Einträge, Reihenfolge änderbar; im Backup enthalten

## 12. Mehrere Titel auf einmal bearbeiten

- [x] Auswahlmodus in Listen (Album, Playlist, Suche, Downloads), „Alle auswählen“
- [x] Aktionen: zur Warteschlange, zu Playlist hinzufügen, herunterladen / Download entfernen, Favorit
- [x] In eigenen Playlists zusätzlich entfernen (mit „Rückgängig“) und gesammelt verschieben (baut auf Punkt 1 auf)

## 13. Playlist-Ordner

- [x] Ordner anlegen, umbenennen, löschen (Playlists bleiben dabei erhalten)
- [x] Playlists hineinschieben und herausnehmen
- [x] Prüfen, ob ein Server-Typ Ordner speichern kann; sonst nur in Nocturne gespeichert (Subsonic vermutlich nicht), im Backup enthalten
  - Vermerk: kein unterstützter Server kann es; Ordner liegen nur in Nocturne.

## Gestrichen

Jam, Link teilen, Mixe, Chromecast, Wear-OS-App, Wecker.

## Prüfen (für alles)

- [x] Rust-Tests, `flutter analyze`, Kotlin-Tests
- [ ] Emulator gegen den Demo-Server (der darf manche Änderungen verweigern)
  - Vermerk: teilweise erledigt (T-0002); Lücken siehe STATUS.md.
- [x] `SPEC.md`, `STATUS.md` und README ergänzen
