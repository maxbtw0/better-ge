# Prüfplan für FS22-Karten und Lua

## Testaufbau

Pro Fall einen neuen Ordner unter `tests/` anlegen. Die Ausgangsdateien und
beide Spielinstallationen bleiben unverändert. Für Speichertests im GIANTS
Editor alle beschreibbaren Ressourcen in die Testkarte kopieren und Pfade
lokal umstellen. Vor und nach dem Test Dateiliste und Prüfsummen vergleichen.

Für jeden Lauf Modversion, Spielversion, Konverter-Commit, gewählte Optionen,
Prüfbericht und Spiel-Log festhalten. In FS22 und FS25 jeweils einen eigenen
leeren Spielstand verwenden. Für Bildvergleiche Position, Uhrzeit und Wetter
angleichen. Erst den unveränderten Kontrollfall prüfen, dann jeweils ein
Merkmal ändern. Für unbekannte Binärformate zuerst Byte-Roundtrip und danach
die Semantik im GIANTS Editor prüfen.

## Karten

| Fall | Aufbau und Handlung | Abnahme |
|---|---|---|
| Gelände | Kleine Höhenkarte mit Rampe, Plateau und vier unterschiedlichen Eckhöhen laden. Einen Punkt anheben, speichern und neu laden. | Ausdehnung, Höhenmaßstab, Ausrichtung und Kollision stimmen an den fünf Kontrollpunkten. Nur der bearbeitete Bereich ändert sich. |
| Foliage | Drei benachbarte Streifen mit leerer Fläche, Gras und einer Feldfrucht in zwei Wachstumsstufen anlegen. Mähen, ernten und neu laden. | Art, Stufe und Übergänge bleiben erhalten. Nur die bearbeiteten Streifen wechseln den Zustand. |
| DensityMaps | Je eine GRLE- und GDM-Probe mit bekannten Kanalwerten und einer Grenze über zwei Kacheln verwenden. Eine Teilfläche bearbeiten. | Unverändert bytegleich. Nach der Bearbeitung stimmen Abmessungen, Kanäle und alle unberührten Zellen. Keine Verschiebung an der Kachelgrenze. |
| Referenzen | Hauptszene mit lokaler Unter-I3D, relativer XML und absichtlich fehlendem Ziel laden. | Bericht führt über die einbindenden Dateien zum fehlenden Ziel. Nach Korrektur verschwindet genau dieser Befund. |

## Lua

Nur selbst erstellte oder geprüfte Testskripte im Spiel laden. Der Konverter
führt Modskripte nicht aus. Vor dem Spieltest die kopierten Lua-Dateien mit
dem Ausgangsmod vergleichen.

| Fall | Aufbau und Handlung | Abnahme |
|---|---|---|
| Laden und Entladen | Ein minimales Skript protokolliert Laden, Aktivierung und Entladen. Spielstand zweimal öffnen und schließen. | Ereignisfolge je Durchlauf vollständig, keine doppelten Registrierungen. |
| API und Eingaben | Eine Spezialisierung mit einer Eingabeaktion, einem XML-Wert und einem lokalen Szenenknoten verwenden. Aktion beim Ein- und Aussteigen testen. | Zustandswechsel genau einmal je Eingabe. Aktion außerhalb des Fahrzeugs inaktiv. Keine unbekannten Methoden im Log. |
| Speichern | Einen Wert ändern, speichern, beenden und neu laden. Danach einen Spielstand ohne diesen Wert laden. | Gespeicherter Wert und definierter Standardwert werden jeweils korrekt gelesen. |
| Fehlerfall | Im Testskript gezielt eine fehlende Funktion referenzieren und mit einer korrigierten Fassung vergleichen. | Spiel-Log nennt Skript und Fehlerstelle. Der Prüfbericht kennzeichnet ungeprüfte Skripte. Die Korrektur entfernt den Laufzeitfehler. |

Je Fall das Ergebnis als bestanden, fehlgeschlagen oder offen vermerken.
Einen erfolgreichen Kopiervorgang und die Funktionsprüfung im Spiel getrennt
ausweisen. Abweichungen zwischen Validator und Spiel-Log mit einem minimalen
Regressionstest festhalten.
