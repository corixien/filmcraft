# Fork-Plan: FilmCraft + Claude-Terminal + Premiere-Übergangspacks

Fork von `storytold/filmcraft` (v0.21.1, MIT OR Apache-2.0) nach `corixien/filmcraft`.
Remotes: `origin` = Fork, `upstream` = ArtCraft-Original.

## Was FilmCraft schon mitbringt (relevant für unsere Features)

- **Rust-Workspace**, 30 Crates + 3 Apps, egui-Oberfläche (`crates/ui-egui`), Engine headless (`crates/engine`).
- **Alles ist ein Command** (`crates/engine/src/commands.rs`, UI-Commands in `crates/ui-egui/src/menus.rs`).
  UI, CLI, Control-Kanal und MCP rufen dieselben Command-IDs auf.
- **MCP-Server existiert bereits**: `filmcraft-cli mcp` (`crates/automation`). Im "Live"-Modus steuert er das
  offene Fenster über den *Agent Link* (`crates/ui-egui/src/agents.rs`, `crates/automation/src/live.rs`):
  Port + Token stehen in `agent-connection.json` im Datenordner, der Server findet das Fenster selbst.
  Einschalten bisher manuell: Settings › AI Integrations › "Let AI agents use this window".
- **Panels** sind ein Enum `PanelKind` in `crates/ui-egui/src/dock.rs` (29 Stück) mit craft-ui-Docking,
  Workspaces und Window-Menü. Ein neues Panel = neue Variante + Draw-Funktion in `crates/ui-egui/src/panels/`.
- **Transitionen** sind datengetrieben: `project::Transition { effect: EffectInstance, start, duration, from, to, align }`,
  Definitionen in `project::effect::effect_defs()`, Rendering in `crates/render` (CPU) und `crates/gpu` (nur Dissolve auf GPU).
- `.prproj`-Import existiert nur als Projektimport (`craft-prproj` in craft-libs), keine Presets/Packs.

## Phase 0 – erledigt
- [x] Ordner `C:\Users\Mateo\Documents\code\filmcraft`
- [x] Fork `github.com/corixien/filmcraft` angelegt und geklont
- [x] Projekt gesichtet (README, AGENTS.md, docs/agents.md, control-protocol.md, architecture.md)

## Phase 1 – Lokal bauen und installieren (nächster Schritt)
Voraussetzungen auf diesem Rechner: Rust 1.100 ✔, MSVC Build Tools 2022 ✔, Git/LFS ✔, ffmpeg ✔ (nur Tests).
Nicht vorhanden: WiX (nur für MSI nötig) → wir bauen **portabel** statt MSI.

1. `cargo build --release -p filmcraft -p filmcraft-cli` (erster Build lang: ~30 Crates + craft-libs per Git, 8 Kerne/15 GB RAM reichen).
2. Ergebnis `target\release\filmcraft.exe` + `filmcraft-cli.exe` nach `%LOCALAPPDATA%\Programs\FilmCraft-Fork\` kopieren
   (kleines Install-Skript `scripts/install-local.ps1`, Startmenü-Verknüpfung).
3. Start prüfen, Demo-Projekt öffnen, `filmcraft-cli mcp --demo` testen.
4. Offene Frage: Fork mit eigenem Namen/AppUserModelID installieren, damit er neben dem offiziellen laufen kann.

## Phase 2 – Claude-Terminal-Panel
Ziel: Panel "Terminal" im Dock, darin läuft `claude`, automatisch mit der aktuellen FilmCraft-Session verbunden.

- **PTY + Emulator:** ConPTY unter Windows. Kandidaten `portable-pty` (MIT) + `alacritty_terminal` (Apache-2.0)
  oder `vt100`; Lizenzen gegen `standards/licences.md` prüfen (im Fork unsere Entscheidung, aber upstream-kompatibel halten).
  Darstellung in egui als eigenes Widget (Zeichenraster, Farben, Cursor, Scrollback, Auswahl, Copy/Paste, Resize).
- **Neue Crate** `crates/terminal` (PTY/Session, ohne egui) + Panel `panels/terminal.rs` (nur Darstellung).
  `PanelKind::Terminal`, Window-Menü, Workspace "Claude".
- **Auto-Verbindung ohne Handarbeit:**
  - Beim Öffnen des Panels Agent Link automatisch aktivieren (in-process, nicht über `prefs.set`, da das Agents
    absichtlich verweigert – die Freigabe ist eine Nutzerhandlung, das Öffnen des Panels ist sie).
  - Panel erzeugt zur Laufzeit eine MCP-Config (Temp-Datei) mit `filmcraft-cli mcp` und startet
    `claude --mcp-config <datei> --strict-mcp-config --add-dir <Projektordner>` mit **cwd = Ordner des aktuellen
    Projekts**. Wechselt das Projekt, wird die Config/Session neu gesetzt (Hinweis im Panel).
  - `--strict-mcp-config` = nur die ausdrücklich aktivierten MCPs: FilmCraft immer an, alles andere per
    Liste in den Settings ("Terminal ▸ MCP-Server") ein-/ausschaltbar.
  - Optional: `CLAUDE.md`/Prompt-Zusatz mit FilmCraft-Kurzreferenz (Command-IDs, Ticks) per `--append-system-prompt`.
- **Gute CLI** (Anforderung "über eine gut funktionierende CLI"): `filmcraft-cli` hat `exec/run/inspect/describe/commands/export`.
  Lücken sammeln, während wir mit Claude arbeiten (z. B. `--live`-Flag statt `--bridge`, Kurz-Aliase, bessere Fehlermeldungen,
  Batch-Skripte), und gezielt schließen.
- Rule 14 beachten: Panel ändert Projektzustand nur über Commands (`terminal.open`, `terminal.restart`, …), damit es auch automatisierbar ist.

## Phase 3 – Premiere-Übergangspacks
Ziel: Packs wie in Premiere benutzen (Presets in Effects-Panel, per Drag auf Schnitt, anpassbar).

Wichtig vorab: "Übergangspacks" sind in der Praxis meist **`.prfpset`-Presets** (Effekt-Presets mit Keyframes,
oft auf Adjustment-Layern/Clip-Kombinationen), teils `.mogrt` oder `.prproj`/Sequenzen zum Kopieren.
Format und Umfang hängen vom konkreten Pack ab → **Beispiel-Packs von dir werden gebraucht** (am besten 2–3 verschiedene).

1. **Analyse:** Struktur der Preset-Dateien (XML/Container) anhand deiner Packs und selbst erstellter Presets dokumentieren
   (`docs/prfpset-format.md`). Clean-Room-Regel des Upstream beachten: Format aus Dateien lesen, die wir/du besitzen, kein fremder Quellcode.
2. **Mapping:** Welche der Premiere-Effekte in den Packs hat FilmCraft schon (Transform, Gaußscher Weichzeichner,
   Richtungsunschärfe, Spiegeln, Offset, Farbkorrektur, Glow …)? Lückenliste → fehlende Effekte nachbauen.
3. **Import:** `transitions.importPack {path}` Command + CLI + Panel "Presets": Pack-Ordner/Datei wählen, Vorschau, Kategorien.
4. **Anwenden wie in Premiere:** Preset auf Schnittpunkt ziehen/doppelklicken → FilmCraft erzeugt die nötigen Clips/Adjustment-Layer/Keyframes,
   Dauer anpassbar, ein Undo-Schritt. Danach Rendering/Export-Test (CPU vs. GPU Parität).
5. Ehrliche Fehlermeldung bei nicht unterstützten Effekten (AGENTS-Regel 15), kein stilles Weglassen.

## Reihenfolge und Arbeitsweise
- Pro Feature ein Branch (`feat/terminal-panel`, `feat/transition-packs`), kleine Commits im Upstream-Stil (`M2.4: …`) optional.
- Checks pro geänderter Crate: `cargo fmt --check`, `cargo clippy -p <crate> --all-targets -- -D warnings`, `cargo test -p <crate>`,
  `cargo xtask layers` bei Dependency-Änderungen.
- Upstream regelmäßig mergen (`git fetch upstream`); Änderungen möglichst in neuen Crates/Dateien halten, damit Merges klein bleiben.
- UI immer über `filmcraft --control 9886` + `ui.screenshot` verifizieren (docs/agents.md §3).

## Risiken
- Terminal-Emulation in egui ist der größte Brocken (Rendering, Eingabe, IME, Performance) – eigener Meilenstein, erst MVP (Text + Farben + Eingabe).
- Upstream-Regeln (z. B. "keine Skripte/Webview", Lizenz-Allowlist) gelten für Upstream-PRs, nicht zwingend für den Fork; wir halten uns daran, wo es nichts kostet.
- Premiere-Packs können Effekte enthalten, die FilmCraft nicht hat → Umfang erst nach Sichtung der echten Packs festlegbar.
- Release-Build-Zeit und Plattenplatz (`target/` mehrere GB).

## Stand: Terminal-Panel (Claude Code)

- Panel `Terminal` + Workspace "Claude"; Terminal-Bibliothek `crates/terminal` (alacritty_terminal).
- Claude Code startet im Projektordner, ohne Trust-/Permission-Fragen, mit FilmCraft-MCP (`--strict-mcp-config`).
- Weitere MCP-Server: Einstellungen > AI Integrations (aus `~/.claude.json` / `.mcp.json`, standardmäßig aus); Auswahl in `<Datenordner>/claude/mcp-enabled.json`.
- Pro Projekt eine Claude-Unterhaltung: `<projekt>.claude-session.json` neben der Projektdatei (ein unverändertes FilmCraft ignoriert sie). Projektwechsel startet die passende Unterhaltung (`--resume`).
- Zentrale Anleitung: `crates/terminal/assets/guide.md`; eigene Ergänzungen in `<Datenordner>/claude/CLAUDE.md`.
- Skills: `crates/terminal/assets/skills/*/SKILL.md`, als Plugin nach `<Datenordner>/claude/plugin` geschrieben (`--plugin-dir`); eigene Skills dort unter `skills/<name>/SKILL.md`.
- Merge mit Upstream: Änderungen an Upstream-Dateien sind klein (Panel-Registrierung, ein Aufruf in settings.rs); alles andere in neuen Dateien.
