# Installer 1.0

Ersetzt `packaging/installer.nsi` durch eine eigene Oberfläche (Rust/egui) im Stil des App-Icons.

## Entscheidungen (26.12.2026)
- Seiten: Willkommen mit Sprache → Speicherort → Optionen → Blender → Installation → Fertig („Better GE starten“).
- Programm nach `C:\Program Files\Better GE`: EXE, Python, DXC, Deinstaller, `scripts\` (Standardskripte),
  `blender_addon\better_ge_bridge.zip` (zum Nachinstallieren).
- Nutzerordner `%APPDATA%\Better GE`: `config.ron`, `scripts\`, `icons\`, `assets\`. Updates und Deinstallation lassen
  ihn stehen, der Deinstaller fragt nach.
- Desktop-Verknüpfung vorausgewählt, `.i3d` mit Better GE öffnen **nicht** vorausgewählt.
- Blender: gefundene Versionen ab 4.2 zum Anhaken; ohne Blender entfällt die Seite.
- Das Leitpfosten-Prefab wird nicht mitgeliefert (Lizenz offen).
- Die gewählte Sprache übernimmt die App.

## Stand
- [x] Klickbarer Entwurf der Seiten
- [x] App: Nutzerordner, Übernahme der Einstellungen aus `%APPDATA%\bettereditor`, Standardskripte aus dem
  Programmordner (haben Vorrang vor den eingebetteten), Version 1.0.0
- [ ] Installer-Oberfläche und Deinstaller; Screenshots aller Seiten für den Nutzer
- [ ] Alte Installation unter `%LOCALAPPDATA%\Programs\Better GE` ablösen (eigene Skripte und Icons übernehmen)

## Zu beachten
- Nur das Kopieren läuft mit Adminrechten. Verknüpfungen, Blender-Add-on und Nutzerordner gehören zum angemeldeten
  Nutzer; bei Anmeldung mit einem anderen Adminkonto landeten sie sonst dort.
- Windows lässt eine vorhandene Standard-App-Wahl für `.i3d` nicht überschreiben.
