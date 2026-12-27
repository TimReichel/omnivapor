# Omnivapor

Lädt Themes und Plugins im Millennium-Format in den Steam-Client für Windows, ohne eine DLL in Steam einzuhängen.
Omnivapor läuft als eigenes Programm und nutzt Steams eingebaute Debug-Schnittstelle (`-cef-enable-debugging`, nur 127.0.0.1:8080).

*Omnivapor loads Millennium themes and plugins into the Steam client on Windows from a separate process, without injecting a DLL. The interface is in German only for now.*

Omnivapor gehört nicht zu Valve oder Millennium und wird von beiden nicht unterstützt. Steam ist eine Marke der Valve Corporation.

## Installieren
1. `omnivapor.exe` aus der [neuesten Veröffentlichung](../../releases/latest) laden und in einen eigenen Ordner legen.
2. Windows warnt beim ersten Start („Der Computer wurde durch Windows geschützt“), weil das Programm nicht signiert ist. Mit „Weitere Informationen“ und „Trotzdem ausführen“ geht es weiter. Wer sichergehen will, vergleicht die Prüfsumme mit `sha256` in `update.json` (`Get-FileHash omnivapor.exe`) oder baut Omnivapor selbst.

Zum Entfernen „Automatisch mit Steam starten“ abwählen, Omnivapor neben der Uhr beenden und die Ordner `%LOCALAPPDATA%\Programs\Omnivapor` und `%APPDATA%\Omnivapor` löschen.

## Benutzen
1. `omnivapor.exe` starten. Themes und Optionen aus Millennium werden übernommen.
2. Falls Millennium aktiv ist: „Millennium pausieren und Steam starten“. Dabei wird `wsock32.dll` im Steam-Ordner nur umbenannt, „Zurück zu Millennium“ macht das rückgängig.
3. „Automatisch mit Steam starten“ anhaken. Danach genügt es, Steam wie gewohnt zu starten.

Eigene Themes gehören nach `%APPDATA%\Omnivapor\themes`.

## Automatischer Start
Das Häkchen macht drei Dinge, und Abwählen nimmt die letzten beiden zurück:
- kopiert Omnivapor nach `%LOCALAPPDATA%\Programs\Omnivapor`
- trägt Omnivapor in den Windows-Autostart des Benutzers ein (`HKCU\...\Run`)
- legt die leere Datei `.cef-enable-remote-debugging` in den Steam-Ordner, damit Steam seine Debug-Schnittstelle bei jedem Start öffnet

Omnivapor wartet dann neben der Uhr auf Steam. Ohne das Häkchen endet das Theme, sobald das Fenster geschlossen wird. Steam baut dabei seine Oberfläche neu auf, Spiele laufen weiter.

## Aufbau
`background.rs` hält das Theme aktiv, das Fenster (`main.rs`) ist ein eigener Prozess. Beide sprechen über `config.json`, `status.json` und `stop` in `%APPDATA%\Omnivapor`.

## Schutzmechanismen
- Macht ein Theme ein Fenster leer, wird es dort nach etwa 2,5 Sekunden zurückgenommen.
- Endet Steam zweimal innerhalb von 20 Sekunden nach dem Laden, schaltet Omnivapor das Theme ab.
- Anmeldung und Kasse werden nie verändert.

## Schutz bei Steam-Updates
Steam benennt bei manchen Updates seine Klassen um, dann passen Themes nicht mehr. `heal.rs` merkt sich in `%APPDATA%\Omnivapor` die Stilregeln der zuletzt gesehenen Version (`steam-klassen.txt`), vergleicht sie nach einem Update mit den neuen und leitet daraus die neuen Namen ab (`umbenannt.txt`). Das Ergebnis steht im Protokoll.
- Gemessen an der echten Umbenennung vom November 2026: 8776 Zuordnungen stimmen mit Millenniums Tabelle überein, 32 weichen ab.
- Umgebaute Bereiche kann das Verfahren nicht retten, dort muss das Theme angepasst werden.
- Fehlt die Datei für die Debug-Schnittstelle, legt Omnivapor sie bei aktivem Autostart neu an.

`data/baseline.txt` ist der mitgelieferte Stand, neu erzeugt mit `omnivapor --steam-dir <Steam> --stand data/baseline.txt`. `data/extra.json` ergänzt Millenniums Tabelle.

## Theme-Skripte
Sie laufen, wenn „Skripte“ angehakt ist. Ein Skript kann Steam steuern, also nur bei Themes einschalten, denen du vertraust.

## Plugins
Gesucht wird in `%APPDATA%\Omnivapor\plugins`, `Steam\millennium\plugins` und `Steam\plugins`. Beim ersten Start gilt die Auswahl aus Millennium, danach die Häkchen im Fenster. Ein Plugin kann Steam steuern und auf Dateien zugreifen, also nur einschalten, wem du vertraust.
- Jeder Lua-Teil läuft in einem eigenen Prozess. Stürzt er ab, startet Omnivapor ihn bis zu dreimal neu, Steam bleibt unberührt.
- Ein Plugin abzuschalten baut Steams Oberfläche neu auf, Spiele laufen weiter.
- Hat ein geladenes Plugin eine Einstellungsseite, steht im Fenster daneben der Knopf „Einstellungen“. Sie öffnet sich im Steam-Fenster (`panel.js`).
- Shop- und Community-Seiten: `webkit.js` und Dateien aus `add_browser_css`/`add_browser_js` laufen in einem abgetrennten Bereich wie bei einer Browser-Erweiterung (`web.js`). Die Skripte der Seite erreichen den Lua-Teil dadurch nicht. Anmeldung und Kasse bleiben immer unberührt.
- Millennium schreibt Steams Dateien um, damit Plugins an interne Funktionen kommen. Omnivapor liest sie stattdessen über die Debug-Schnittstelle (`internals.js`, `expose_internals` in `engine.rs`).
- Findet ein Plugin wegen Steams neuer Schreibweise für Zeichenketten nichts, wird seine Suche mit der alten Schreibweise wiederholt (`ready.js`). Korrekturen für einzelne Plugins stehen in `data/plugin-fixes.json`.

Geprüft mit Size on Disk 1.2.1 und Achievement Groups 2.1.1 gegen die Dateien von Steam-Oberfläche 11347972.

## Updates
Omnivapor fragt einmal am Tag bei GitHub nach einer neuen Fassung und bietet sie im Fenster an. Eingespielt wird sie erst nach dem Klick. Dabei wird nichts übertragen, was nicht zu jedem Webabruf gehört (IP-Adresse, Programmname). „Nach Updates suchen“ unten im Fenster schaltet das ab.
- Alle Kopien des Programms werden getauscht. Stimmt die Prüfsumme nicht, ändert sich nichts. Startet die neue Fassung nicht, kommt die alte zurück.
- Ohne Internet: `omnivapor.exe` und `update.json` (`version`, `sha256`, `notes`) in `Downloads\Omnivapor\update` oder in den Ordner `update` neben dem Programm legen. `test/paket.sh` baut ein solches Paket.

Neue Fassung veröffentlichen: Version in `Cargo.toml` erhöhen, in `NEUES.md` oben einen Abschnitt mit derselben Nummer ergänzen und auf `main` bringen. GitHub baut und veröffentlicht sie dann. Die Adresse für Updates ist `repository` in `Cargo.toml`.

## Grenzen
- Nicht unterstützt: Plugins mit Python-Teil, Plugins im `.star`-Format.
- Nicht unterstützt: direkter Zugriff von Plugins auf die Debug-Schnittstelle (`ChromeDevToolsProtocol`). Extendium, das Chrome-Erweiterungen in Steam lädt, braucht ihn.
- Plugins sehen auf Webseiten Steams Daten (`g_…`), können aber keine Funktionen der Seite aufrufen. Dateien fremder Server, die Steam auf seinen Seiten verbietet (zum Beispiel Schriften), bleiben gesperrt.
- Solange Steam mit offener Schnittstelle läuft, können andere Programme auf demselben PC Steam darüber fernsteuern.

## Bauen und testen
    cargo test
    cargo build --release --target x86_64-pc-windows-gnu

Nach geänderten Abhängigkeiten `python3 sdk/lizenzen.py` ausführen, das sammelt die Lizenztexte für den Knopf „Lizenzen“.

## Lizenz und Herkunft
Omnivapor steht unter der MIT-Lizenz (siehe `LICENSE`). Die Lizenzen aller enthaltenen Pakete stehen in `data/lizenzen.txt`.

`data/baseline.txt` enthält nur Prüfwerte und Klassennamen, keine Dateien von Steam.

`data/classmap.json` stammt aus [Millennium](https://github.com/SteamClientHomebrew/Millennium), Copyright (c) 2026 Project Millennium, MIT-Lizenz (siehe `LICENSE-Millennium.md`).

`data/sdk.js` ist Millenniums Plugin-Schnittstelle `@steambrew/sdk` 1.1.2 (Commit 97b5a33), LGPL-2.1 (siehe `LICENSE-SDK-LGPL.txt`), mit einer kleinen, in `sdk/bauen.mjs` beschriebenen Änderung. Der Quelltext liegt jeder Veröffentlichung als `sdk-quelle.tar.gz` bei. Neu bauen: Ordner `src/typescript/sdk` aus dem Millennium-Repository nehmen, `bauen.mjs` hineinlegen, `npm install esbuild`, `node bauen.mjs`. Eine eigene Fassung lässt sich ohne Neubau als `%APPDATA%\Omnivapor\sdk.js` einsetzen.
