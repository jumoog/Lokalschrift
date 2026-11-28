# Lokalschrift

Lokales Diktat und Meeting-Transkripte für Windows, abgestimmt auf Deutsch. Taste halten, sprechen,
loslassen, und der Text landet in der App, die gerade den Fokus hat. Oder nimm ein Meeting auf und erhalte
ein Transkript, das zeigt, wer was gesagt hat, auf Wunsch mit Zusammenfassung und Aufgabenliste. Audio
verlässt nie den Rechner, und deine Daten liegen verschlüsselt auf der Platte.

Die App ist durchgehend auf Deutsch. Lokalschrift ist in Rust geschrieben und wird in einem Docker-Container
gebaut, die Werkzeuge musst du also nicht einrichten.

## Installieren

Führe `lokalschrift-setup-<version>.exe` von der Release-Seite aus und installiere immer nach
`Program Files` (siehe [Sicherheit](#sicherheit)).

Beim ersten Start lädt Lokalschrift das Modell für die Spracherkennung herunter (etwa 3,2 GB) und kompiliert
es für die NPU (etwa 2 Minuten). Danach arbeitet es offline und startet in etwa 10 Sekunden.

Lokalschrift sitzt im Infobereich der Taskleiste. Beim Starten öffnet sich sein Fenster, ebenso beim Klick
auf das Symbol, das Windows auch unter dem Pfeil neben der Uhr ablegen kann. Startest du Lokalschrift,
während es schon läuft, öffnet sich dasselbe Fenster. Minimierst du das Fenster, verschwindet es aus der
Taskleiste und wartet im Infobereich; ein Klick auf das Symbol holt es ohne neue Abfrage zurück. Das gilt
auch für „Desktop anzeigen“ (Windows+D): Ein zweites Windows+D holt Lokalschrift nicht zurück, nur das
Symbol. Diktat, Aufnahme und das Symbol neben der Uhr funktionieren auch ohne das Fenster.

Jedes Mal, wenn sich das Fenster öffnet, fragt Windows zuerst, ob du es bist: per PIN, Fingerabdruck oder
Gesicht, wenn Windows Hello eingerichtet ist, sonst per Windows-Passwort. Vorher ist nichts zu sehen, und das
Schließen des Fensters sperrt es wieder.

**Mit Windows starten:** In den Einstellungen kann Lokalschrift beim Anmelden an Windows starten, im
Infobereich und ohne Fenster. Standardmäßig ist das aus. Es nutzt die Autostart-Liste deines eigenen Kontos,
braucht also keine Administratorrechte und erscheint im Task-Manager unter den Autostart-Apps. Lokalschrift
lädt dann bei jeder Anmeldung die Spracherkennung, die etwa 5 GB Arbeitsspeicher belegt, und das Sprachmodell,
wenn Diktate umformuliert werden, das mehrere GB zusätzlich belegt. Schalte es in der installierten Kopie ein:
Ein Eintrag für eine andere Kopie zählt nicht als eingeschaltet, und eine Kopie außerhalb von `Program Files`
könnte Dateien laden, die andere danebengelegt haben.

## Diktat

Halte **Strg rechts** zum Sprechen (in den Einstellungen änderbar) und lass los, dann landet der Text in der
App mit dem Fokus. Drückst du dabei eine andere Taste, bricht das die Aufnahme ab, damit Kürzel wie
Strg rechts+C weiter funktionieren.

- **Lange Diktate:** In den Einstellungen lässt sich die Taste so ändern, dass ein Druck die Aufnahme startet
  und der nächste sie beendet. Du kannst dann weitertippen, Escape verwirft die Aufnahme, und nach 10 Minuten
  stoppt sie von selbst, damit das Mikrofon nicht versehentlich offen bleibt. Der Text landet dann im Verlauf,
  statt eingefügt zu werden. Weil die Taste erst beim Loslassen zählt, beginnt die Aufnahme einen Moment
  später als beim Halten.
- **Zwischenablage:** Nach dem Einfügen enthält sie wieder, was vorher darin lag. In den Einstellungen kannst
  du stattdessen den diktierten Text dort lassen, den andere Programme dann lesen können, solange er dort
  liegt, oder die Zwischenablage leer lassen.
- **Umformulieren:** Die Einstellungen können Diktate flüssiger umformulieren lassen, ohne Füllwörter und
  Satzabbrüche, mit dem Sprachmodell auf diesem Rechner. Standardmäßig ist das aus. Jedes Diktat dauert dann
  einige Sekunden länger, und das Modell bleibt im Arbeitsspeicher und belegt mehrere GB. Was du gesagt hast,
  bleibt im Verlauf. Wechselst du das Fenster, bevor der Text fertig ist, wird er nicht eingefügt. Bei wenigen
  Wörtern, einem sehr langen Diktat oder während eine Zusammenfassung entsteht, bleibt der Text so, wie du ihn
  gesprochen hast.
- **Wörterbuch:** Im Tab **Wörterbuch** legst du fest, was Lokalschrift nach dem Transkribieren ersetzt, etwa
  falsch erkannte Namen.

## Meetings

**Hol vor der Aufnahme das Einverständnis aller ein.** Menschen ohne ihr Einverständnis aufzunehmen ist an
vielen Orten verboten, auch in Deutschland.

### Aufnehmen

Öffne den Tab **Meetings** oder das Menü am Symbol neben der Uhr und wähle **Meeting aufnehmen**. Lokalschrift
nimmt dein Mikrofon und alles auf, was der Rechner abspielt. So funktioniert es mit jeder Anruf-App, ohne dem
Anruf beizutreten. Während der Aufnahme bleibt das Symbol rot, und oben am Bildschirm bleibt eine kleine
Aufnahmeanzeige sichtbar. Das Transkript entsteht, nachdem du gestoppt hast. Du kannst auch eine Audio- oder
Videodatei importieren.

- **Teams-Meetings:** Beginnt eins, fragt Lokalschrift unten am Bildschirm, ob es aufnehmen soll:
  „Teams-Meeting erkannt. Strg rechts drücken, um aufzunehmen, sobald alle zugestimmt haben.“ Die Frage ist
  eine eigene Einblendung, keine Windows-Benachrichtigung, und erscheint deshalb auch bei „Nicht stören“. Sie
  nimmt Teams die Tastatur nicht weg. Nichts wird aufgenommen, bevor du **Strg rechts** allein drückst und
  loslässt. Strg rechts zusammen mit einer anderen Taste zählt nicht, und eine Taste, die du schon gedrückt
  hieltest, als die Frage erschien, auch nicht. Das ✕ schließt sie. Ohne Antwort verschwindet sie nach etwa
  zwei Minuten, und sonst, sobald das Meeting endet oder eine Aufnahme läuft. Danach startest du die Aufnahme
  über **Meeting aufnehmen** im Tray-Menü. Eine über die Frage gestartete Aufnahme stoppt von selbst etwa eine
  Minute nach dem Ende des Meetings. Eine Aufnahme, die du selbst startest, stoppst du auch selbst. Lokalschrift bemerkt das
  Meeting über die Windows-Liste der Apps, die Audio nutzen, braucht also keine Einrichtung in Teams und hört
  nichts mit. Das Angebot lässt sich in den Einstellungen ausschalten.
- **Stummgeschaltet in Teams:** Lokalschrift nimmt dein Mikrofon selbst auf, nicht über Teams. Bist du in Teams
  stummgeschaltet, lässt es dein Mikrofon trotzdem aus der Aufnahme weg, solange es das erkennt. Die
  Aufnahmeanzeige zeigt dann **In Teams stumm**, und der Systemton läuft weiter. Dafür liest Lokalschrift die
  Beschriftung des Stummschalters im Meeting-Fenster von Teams über UI Automation, die Schnittstelle für
  Bildschirmleser, ohne etwas daran zu ändern, und ob Teams im Lautstärkemixer von Windows stummgeschaltet ist.
  Einen anderen Weg gibt es nicht mehr, seit Microsoft am 30. Juni 2026 die Schnittstelle für Geräte anderer
  Hersteller abgeschaltet hat. Ausschalten lässt sich das unter **Einstellungen → Meetings**. Grenzen stehen
  unter [Grenzen](#grenzen).
- **Selbst stummschalten:** Wähle während der Aufnahme **Mikrofon stummschalten**, im Tab **Meetings** oder im
  Menü am Symbol neben der Uhr. Die Aufnahmeanzeige zeigt dann **Mikrofon stumm**, und dein Mikrofon nimmt
  erst wieder auf, wenn du **Mikrofon wieder aufnehmen** wählst. Jede neue Aufnahme beginnt mit eingeschaltetem
  Mikrofon. Ohne Systemton, etwa an einem Tisch, ist das Mikrofon die ganze Aufnahme, und stummgeschaltet
  bleibt diese Zeit leer.
- **Audio:** Es wird gelöscht, sobald das Transkript fertig ist, außer du schaltest in den Einstellungen
  **Meeting-Audio nach dem Transkribieren behalten** ein. Bis dahin bleibt es verschlüsselt in
  `%LOCALAPPDATA%\Lokalschrift\meetings`. Stürzt Lokalschrift während einer Aufnahme ab oder wird beendet,
  transkribiert der nächste Start, was gespeichert wurde.

### Transkript

- Dein Mikrofon heißt **Ich**, Personen im Systemton heißen **Sprecher 1**, **Sprecher 2** und so weiter. Ohne
  Systemton, etwa an einem Tisch, wird das Mikrofon in Sprecher aufgeteilt. Weißt du, wie viele Personen
  sprechen, wähle das vor der Aufnahme oder dem Import unter **Anzahl Sprecher**.
- Benenne Sprecher pro Meeting um. Bekommen zwei Sprecher denselben Namen, werden sie im Transkript
  zusammengeführt.
- Ist **Meeting-Audio nach dem Transkribieren behalten** an:
  - spielt ein Klick auf einen Teil des Transkripts ihn ab, ein zweiter Klick stoppt ihn. Das Audio wird nur in
    den Arbeitsspeicher entschlüsselt und verworfen, wenn du ein anderes Meeting wählst oder das Fenster
    schließt.
  - verarbeitet **Sprecher neu trennen** ein Meeting noch einmal mit der aktuellen Wahl unter
    **Anzahl Sprecher**. Das setzt seine Sprechernamen zurück.
- Klicke einen Teil mit rechts an und wähle **Wort korrigieren…**, um ein Wort im gesamten Transkript dieses
  Meetings zu ändern und es auf Wunsch ins Wörterbuch aufzunehmen, damit es von da an stimmt. Das trifft nur
  ganze Wörter.
- Durchsuche alle Meetings und kopiere oder exportiere ein Transkript samt Zusammenfassung als Markdown.
- **Erst schreiben, dann den Sprechern zuordnen (Test)** unter **Einstellungen → Meetings** ändert, wie Whisper
  ein Meeting schreibt. Ohne den Haken bekommt Whisper jeden Abschnitt eines Sprechers einzeln, oft nur ein paar
  Sekunden. Mit dem Haken bekommt es jede zusammenhängende Strecke Sprache am Stück, über Sprecherwechsel
  hinweg, in Stücken bis 28 Sekunden. Es nennt dazu Anfang und Ende jeder Phrase, und jede Phrase bekommt den
  Sprecher, der den größten Teil davon spricht. Das gilt nur mit Whisper als Spracherkennung und für Meetings,
  die ab dem Haken verarbeitet werden. Mit Parakeet ändert sich nichts. Was dabei schiefgehen kann, steht unter
  [Grenzen](#grenzen).

### Zusammenfassungen

**Zusammenfassen** schreibt eine Zusammenfassung mit Entscheidungen, Aufgaben und offenen Fragen, mit einem
Sprachmodell, das auf diesem Rechner läuft. Es wird bei der ersten Nutzung einmal heruntergeladen, etwa 4,7 GB.
In den Einstellungen gibt es zwei Alternativen, beide standardmäßig aus:

- **Claude:** Ist [Claude Code](https://claude.com/claude-code) installiert und angemeldet, kann Lokalschrift
  Claude nutzen. Das geht schneller und braucht keinen Download, schickt das Transkript aber an Anthropic
  (siehe [Sicherheit](#sicherheit)).
- **Ein Modellserver auf diesem Rechner,** etwa LiteLLM oder LightLLM, über die Chat-API im OpenAI-Stil. Gib dazu
  seine Adresse, den Namen des Modells und, falls nötig, einen Schlüssel an.

### Aufgaben

Der Tab **Aufgaben** listet die Aufgaben aus deinen Meeting-Zusammenfassungen unter ihren Meetings auf, mit
wer, was und bis wann, soweit das Meeting es gesagt hat. Der Titel des Meetings führt dorthin. Zusammenfassungen,
die älter sind als diese Liste, werden einmal gelesen, ohne dass ein Modell läuft, und nichts an dieser Liste
verlässt deinen Rechner. Eine Aufgabe erscheint erst, nachdem du zusammengefasst hast.

- Hake eine erledigte Aufgabe ab, dann verschwindet sie, außer du lässt dir Erledigtes anzeigen. Du kannst
  Aufgaben ändern und löschen oder eigene hinzufügen.
- Eine gelöschte Aufgabe aus einer Zusammenfassung bleibt weg, und Lokalschrift behält ihre Zeile verschlüsselt,
  um sie wiederzuerkennen. Wie die Zusammenfassung mit derselben Zeile verschwindet sie, wenn du das Meeting
  löschst. Das nimmt die Aufgaben dieses Meetings mit, deine selbst hinzugefügten bleiben.
- Fasst du ein Meeting erneut zusammen, verdoppelt das seine Aufgaben nicht und behält deine Haken und
  Änderungen. Eine Aufgabe, die in der neuen Zusammenfassung fehlt, verschwindet, außer du hast sie abgehakt
  oder geändert.
- Das Benennen eines Sprechers trägt den Namen auch in seine Aufgaben ein.
- Du kannst nach Person filtern, die Liste durchsuchen und das Angezeigte als Text kopieren, ohne die
  Meeting-Titel. Die Kopie ist so markiert, dass sie nicht in den Windows-Zwischenablageverlauf und die
  Synchronisierung gelangt, aber andere laufende Apps können sie lesen, solange sie dort liegt.

### Stimmen wiedererkennen

Unter **Einstellungen → Meetings** kann **Stimmen in späteren Meetings wiedererkennen** eingeschaltet werden,
standardmäßig ist das aus. Lokalschrift erstellt dann von jedem Sprecher in den ab da verarbeiteten Meetings
einen Stimmabdruck, das Benennen eines Sprechers merkt sich seine Stimme, und spätere Meetings schlagen dir
diesen Namen zur Bestätigung vor. **Ein Stimmabdruck ist ein biometrisches Datum über eine Person, prüfe also,
ob das für deine Meetings erlaubt ist.**

- Stimmabdrücke bleiben auf diesem Rechner in der verschlüsselten Datenbank. Unter
  **Einstellungen → Sprecher** kannst du jede Person vergessen lassen, das entfernt auch ihre Abdrücke aus den
  Meetings.
- Der Abdruck eines Sprechers bleibt bei seinem Meeting, auch wenn du niemanden benennst, bis du das Meeting
  löschst oder die Funktion ausschaltest. Das Ausschalten behält die Personen, die du benannt hast, bis du sie
  vergessen lässt.
- Verglichen werden nur Abdrücke, die mit demselben Modell unter **Sprecher trennen** entstanden sind.
- Ein Abdruck braucht mindestens 10 Sekunden zusammenhängende Sprache einer Person und hört nur Abschnitte mit
  mindestens drei Wörtern und etwa einem Wort pro Sekunde, also keine einzelnen Einwürfe, die über Stille oder
  das Echo eines Anrufs gestreckt sind. Wer nur kurz einwirft, bekommt deshalb keinen Abdruck.
- Auch deine eigene Stimme zählt, in einem Anruf auch vom Mikrofon, sobald du dich selbst benennst.
- Beim Benennen sagt Lokalschrift sofort, ob die Stimme gemerkt wurde und falls nicht, warum, und die
  Einstellungen listen die Namen auf, deren Stimme sich nicht merken ließ. Ein Meeting, das niemanden
  vorschlägt, nennt den Grund, etwa dass das Wiedererkennen aus war, ein anderes Modell, zu wenig Sprache oder
  wer am nächsten kam.

Wie gut das klappt und wo nicht, steht unter [Grenzen](#grenzen).

## Verschlüsselung

Verlauf, Wörterbuch, Transkripte, Zusammenfassungen, Aufgaben, Stimmabdrücke, Einstellungen und Meeting-Audio
liegen verschlüsselt auf der Platte.

- Beim ersten Start erzeugt Lokalschrift einen zufälligen 256-Bit-Schlüssel. Er liegt nur als `key.dpapi` vor,
  geschützt durch Windows DPAPI, das ihn an dein Windows-Konto bindet.
- Die Datenbank nutzt SQLCipher (AES-256), das Audio AES-256-GCM in authentifizierten Blöcken.
- Daten früherer Versionen, auch der Python-Versionen, bleiben lesbar. Älterer Klartext wird beim nächsten
  Start umgewandelt und erst überschrieben und entfernt, wenn die verschlüsselte Kopie geprüft ist. SSDs können
  alte Kopien überschriebener Daten behalten, nutze für vollen Schutz also BitLocker.

**Wogegen das schützt:** jemanden, der die Dateien kopiert, andere Windows-Konten und eine gestohlene Platte,
sofern das Windows-Konto sicher ist. Es schützt nicht vor Schadsoftware, die unter deinem Konto läuft, und nicht
bei Exporten, denn das sind Klartextdateien, die du selbst erstellst. Die Abfrage beim Öffnen des Fensters hält
jemanden an deinem entsperrten Rechner fern, aber nur vom Fenster: Diese Person könnte weiterhin diktieren,
aufnehmen oder Benachrichtigungen lesen, etwa den Titel eines Meetings, und ein offen gelassenes Fenster bleibt
offen. Das Protokoll enthält Zeiten und Fehler, aber keinen Transkripttext und keinen Windows-Benutzernamen.

**Bildschirmteilen:** Das Hauptfenster und alle Einblendungen, also die Diktier-Einblendung, die
Aufnahmeanzeige oben und die Frage, ob ein Meeting aufgenommen werden soll, bleiben aus dem Bildschirmteilen und
aus Screenshots heraus, auch aus deinen eigenen, außer du schaltest das in den Einstellungen aus. Das soll
verhindern, dass du versehentlich etwas zeigst, etwa dass du ein Meeting aufnimmst. Nicht abgedeckt sind
Windows-Benachrichtigungen und die Dateidialoge für Import und Export. Eine auf den Bildschirm gerichtete Kamera
sieht alles weiterhin, und Windows-Versionen vor 10 2004 zeigen stattdessen schwarze Rechtecke.

**Ist der Schlüssel weg, sind die Daten weg, außer du hast eine [Sicherung](#sicherung).** Ohne sie gibt es
keine Wiederherstellung, wenn `key.dpapi` gelöscht wird oder das Windows-Konto verloren geht. Auch ein
erzwungenes Zurücksetzen des Passworts durch einen Administrator kann DPAPI-Schlüssel ungültig machen.
Lokalschrift meldet das, statt einen neuen Schlüssel anzulegen.

## Sicherung

Unter **Einstellungen → Sicherung** erstellst du eine Sicherung: eine Datei mit Verlauf, Wörterbuch, Meetings
samt Transkripten und Zusammenfassungen, Aufgaben, Sprechern und ihren Stimmabdrücken, Einstellungen und
behaltenem Meeting-Audio. Die Modelle sind nicht enthalten, Lokalschrift lädt sie nach dem Wiederherstellen
neu herunter.

- Die Datei ist mit einer Passphrase verschlüsselt, die du wählst, mindestens 10 Zeichen lang: Argon2id mit
  64 MB Speicher leitet daraus einen Schlüssel ab, und AES-256-GCM versiegelt die Datei in Abschnitten, sodass
  eine abgeschnittene, veränderte oder umsortierte Datei nicht geöffnet wird. Sie ist nicht an Windows
  gebunden, du kannst sie also auf einem anderen Rechner oder nach dem Zurücksetzen deines Passworts
  wiederherstellen.
- **Ohne die Passphrase lässt sich die Sicherung nicht öffnen, von niemandem.** Vergisst du sie, ist die
  Sicherung verloren. Wer die Datei und die Passphrase hat, hat alles darin, auch die Stimmabdrücke.
- Lokalschrift öffnet jede neue Sicherung zur Probe, bevor es sie als erstellt meldet und eine ältere Datei
  mit demselben Namen ersetzt.
- Speichere sie nicht nur auf diesem Rechner, sondern etwa auf einem USB-Stick oder in deinem Cloud-Speicher.
  Sie zeigt den Stand von dem Moment, in dem du sie erstellst. Lokalschrift erstellt keine Sicherungen von
  selbst.
- Lokalschrift hält die Datenbank nur für den Moment fest, in dem es sie kopiert. Diktat und Aufnahme laufen
  dabei weiter. Ein Meeting, das gerade aufgenommen wird, ist nur bis zu diesem Moment enthalten.

**Wiederherstellen** ersetzt alle Daten von Lokalschrift auf diesem Rechner durch die der Sicherung.

- Lokalschrift prüft die ganze Datei und entpackt sie in einen eigenen Ordner, bevor es etwas ändert.
- Beim nächsten Start legt es die bisherigen Daten in einen Ordner `vor-wiederherstellung-<Datum>` im
  Datenordner und setzt die Sicherung an ihre Stelle. Gelöscht wird nichts: Brauchst du die bisherigen Daten
  nicht mehr, lösche den Ordner selbst.
- Bis dahin zeigt **Einstellungen → Sicherung** die wartende Sicherung, und **Nicht wiederherstellen** bricht
  ab. Was du bis zum Neustart noch diktierst oder aufnimmst, landet sonst ebenfalls im Ordner
  `vor-wiederherstellung-<Datum>`.
- Während einer Meeting-Aufnahme lässt sich nichts wiederherstellen.
- Kann Lokalschrift deine Daten beim Start nicht öffnen, etwa nach dem Zurücksetzen deines Windows-Passworts,
  bietet es das Wiederherstellen gleich dort an.

## Sicherheit

- **Installationsort:** Installiere immer nach `Program Files`. Windows lädt DLLs aus dem eigenen Ordner einer
  exe, eine Kopie von Lokalschrift in einem für Benutzer beschreibbaren Ordner, etwa Downloads, kann also eine
  untergeschobene DLL laden.
- **Modelle** sind auf genaue Commits festgelegt und werden gegen SHA-256-Prüfsummen in
  `src/models/manifest.rs` geprüft. Sobald sie vorhanden sind, baut nichts mehr eine Netzwerkverbindung auf.
- **Native Bibliotheken** stammen aus festen offiziellen Releases, werden gegen Prüfsummen in
  `packaging/runtime.ps1` geprüft und aus dem eigenen Ordner `runtime` von Lokalschrift geladen, vor allen
  Kopien im System.
- **Importierte Dateien** dekodiert [Symphonia](https://github.com/pdeljanov/Symphonia), geschrieben im
  speichersicheren Rust. Symphonia öffnet nie andere Dateien oder URLs.
- **Zwischenablage:** Eingefügter und kopierter Text ist so markiert, dass er nicht in den
  Windows-Zwischenablageverlauf und die Cloud-Synchronisierung gelangt. Andere laufende Apps können ihn lesen,
  solange er dort liegt, und Remotedesktop kann ihn auf den Client-Rechner übertragen.
- **Zusammenfassungen mit Claude** sind das Einzige, was Meeting-Text von diesem Rechner schickt: Transkript
  und Sprechernamen gehen bei jedem Zusammenfassen über dein Claude-Code-Konto an Anthropic, zu den Bedingungen
  dieses Kontos. Audio nicht. Lokalschrift startet `claude -p` ohne Werkzeuge, ohne deine
  Claude-Code-Anpassungen, aus einem leeren Ordner und ohne die Sitzung zu speichern, weil Claude Code sie sonst
  im Klartext behalten würde. Für diese Aufrufe schaltet es auch die Telemetrie und Fehlerberichte von
  Claude Code aus. Das Transkript läuft über stdin, nicht über die Befehlszeile. Das braucht keinen
  API-Schlüssel, und Lokalschrift sieht deine Anmeldung nie. Claude Code hat keinen Inkognito-Modus: Ob
  Anthropic den Text behält oder damit trainieren darf, hängt von den Einstellungen und dem Tarif deines Kontos
  ab, die Lokalschrift nicht ändern kann. Prüfe sie also, bevor du das einschaltest.
- **Zusammenfassungen mit einem lokalen Server:** Lokalschrift akzeptiert nur eine Adresse auf diesem Rechner
  und folgt keinen Weiterleitungen und keinem Proxy. Es kann nicht sehen, was der Server danach tut: Ein
  LiteLLM-Proxy kann das Transkript an einen Cloud-Anbieter weitergeben, prüfe also, wie deiner eingerichtet
  ist. Sein Schlüssel liegt in der verschlüsselten Datenbank. Lokalschrift kann nicht erkennen, wer an diesem
  Port lauscht: Läuft der Server nicht, könnte ein anderes Programm den Port belegt haben, auch aus einem anderen
  Windows-Konto, und bekäme Transkript und Schlüssel.
- **Was im Meeting gesagt wird,** erreicht das Sprachmodell und könnte versuchen zu steuern, was es schreibt. Das
  Modell hat keine Werkzeuge und kann nichts erreichen, und sein Text wird ohne Links und Bilder angezeigt. Es
  kann trotzdem eine falsche Behauptung aus dem Meeting wiederholen, als wäre sie eine Tatsache.

## So funktioniert es

- **Sprache:** [primeline-parakeet](https://huggingface.co/primeline/parakeet-primeline) (CC BY 4.0), ein
  deutsches Fine-Tuning von NVIDIA Parakeet TDT 0.6B v3, über den
  [ONNX-Export](https://huggingface.co/OpenVoiceOS/primeline-parakeet-onnx) von OpenVoiceOS. Unter
  **Einstellungen → Diktat** lässt sich stattdessen
  [Whisper large-v3-turbo](https://huggingface.co/OpenVINO/whisper-large-v3-turbo-int8-ov) (MIT, int8 für
  OpenVINO) wählen, das über die C-API von OpenVINO GenAI läuft und immer Deutsch schreibt. Die Wahl gilt für
  Diktate und für Meetings, die danach verarbeitet werden. Auf den 363 deutschen Sätzen des FLEURS-Testsets
  (76 Minuten, vorgelesen) schrieb Parakeet 6,2 % der Wörter falsch und Whisper 5,1 %, Whisper brauchte auf der
  NPU aber etwa sechsmal so lange. Whisper lädt einmal 0,8 GB herunter, und sein erster Start dauert einige
  Minuten, danach wenige Sekunden.
- **NPU:** Der Encoder läuft über die C-API von OpenVINO auf der Intel-NPU. Die NPU braucht feste
  Eingabegrößen, er wird also für 5 s und 20 s kompiliert, und kürzeres Audio wird aufgefüllt. Längere Diktate
  werden an leisen Stellen geteilt. Audiomerkmale und die Dekodierschleife sind natives Rust, der Decoder läuft
  auf der CPU. Ohne NPU weicht Lokalschrift auf die CPU aus. Um ein Gerät zu erzwingen, setze `LOKALSCHRIFT_DEVICE` auf
  `NPU` oder `CPU`.
- **Sprecher:** die C-API von [sherpa-onnx](https://github.com/k2-fsa/sherpa-onnx) mit pyannote-Segmentierung
  und 3D-Speaker-ERes2Net-Embeddings auf der CPU. Das ist der langsame Teil der Meeting-Verarbeitung. Bei
  **Auto** werden die gefundenen Sprecher anschließend über Stimmabdrücke von bis zu zwei Minuten verglichen,
  und ähnlich klingende werden zusammengeführt. Die Einstellungen bieten drei Modelle zum Unterscheiden von
  Stimmen: ERes2Net, die Voreinstellung und im Test das zuverlässigste; TitaNet Large (NVIDIA, CC BY 4.0), das
  nah herankam, aber nur mit einer einzigen genauen Einstellung; und CAM++, etwa doppelt so schnell, aber oft
  falsch bei der Anzahl der Personen. Die anderen werden bei der ersten Nutzung einmal heruntergeladen und
  gelten ab dem nächsten Meeting.
- **Zusammenfassungen:** [Qwen3-8B](https://huggingface.co/OpenVINO/Qwen3-8B-int4-cw-ov) (Apache 2.0) über die
  C-API von OpenVINO GenAI. Lange Meetings werden abschnittsweise gelesen und die entstandenen Listen
  zusammengeführt. Das Modell wird nur geladen, solange es gebraucht wird.
- **Daten:** Die verschlüsselte Datenbank, der Schlüssel, das Protokoll, die Modelle und die kompilierten
  Modelle liegen in `%LOCALAPPDATA%\Lokalschrift`. Beim Deinstallieren bleiben sie dort.

## Grenzen

**Diktat**

- In Apps, die als Administrator laufen, funktioniert das Einfügen nur, wenn Lokalschrift auch so läuft. Der
  Text wird trotzdem im Verlauf gespeichert.
- Das Mikrofon öffnet sich, wenn die Taste gedrückt wird. Beginne also einen Moment nach dem Drücken zu
  sprechen.
- Das Wörterbuch korrigiert den Text erst nach dem Transkribieren. Neue Wörter kann es dem Modell nicht
  beibringen.
- Das Umformulieren kann den Sinn ändern: Im Test wurde aus „ich denke“ „ich dachte“. Ein Ergebnis mit anderen
  Zahlen, vielen neuen Wörtern oder einer stark abweichenden Länge wird nicht verwendet, ein Diktat kann also
  so bleiben, wie du es gesprochen hast. Kleinere Änderungen fallen nicht auf, lies also, was es schreibt,
  bevor du es weitergibst.

**Spracherkennung**

- Das Modell kann Sprache, die es nicht versteht, etwa einen sehr starken Akzent, stillschweigend auslassen,
  wenn sie im selben Abschnitt mit deutlicher Sprache vorkommt.
- Whisper erfindet bei Stille oder Rauschen Text wie „Vielen Dank.“ oder „Amen.“. Lokalschrift gibt ihm deshalb
  nur, was sich wie Sprache hebt und senkt. Das hielt Stille, Rauschen und Brummen im Test fern, ließ aber auf
  AMI-Meetings 1,5 % der Einwürfe unter einer Sekunde weg. Bei Gesprächen mit Pausen und Füllwörtern ist
  Whisper weniger gründlich geprüft als bei vorgelesenen Sätzen.
- Whisper hört 30 Sekunden auf einmal. Längere Abschnitte eines Meetings schneidet Lokalschrift deshalb an der
  leisesten Stelle vor 28 Sekunden. Fällt der Schnitt doch in ein Wort, kann dieses Wort fehlen oder doppelt
  vorkommen. Scheitert Whisper an einem Stück, schlägt das ganze Meeting fehl, und die Meldung nennt die Länge
  des Stücks. Die Aufnahme bleibt erhalten: **Erneut versuchen** verarbeitet sie noch einmal, auch nach einem Wechsel auf Parakeet.
- Ist Whisper gewählt, schreibt in Meetings trotzdem Parakeet alle Abschnitte unter 5 Sekunden, auf der CPU
  neben Whisper. Bei kurzen Einwürfen erfindet Whisper am ehesten etwas, und es braucht etwa sechsmal so lange.
  Diktate bleiben bei Whisper. Das geht nur, wenn Parakeet schon heruntergeladen ist (**Einstellungen → Modelle**),
  denn die Wahl von Whisper lädt nichts nebenbei herunter. Fehlt Parakeet oder lässt es sich nicht laden, schreibt
  Whisper auch die kurzen Abschnitte. Parakeet belegt dafür zusätzlich rund 0,7 GB Arbeitsspeicher, solange
  Lokalschrift läuft.
- **Erst schreiben, dann den Sprechern zuordnen** ist ein Test und kaum gemessen, vor allem nicht an deutschen
  Meetings. Whisper nennt Zeiten pro Phrase, nicht pro Wort. Wechselt der Sprecher mitten in einer Phrase, steht
  sie als **Nicht zugeordnet**, statt geraten zu werden, sobald die zweite Person darin mindestens eine Sekunde
  und ein Fünftel der Phrase spricht. Ein kürzerer Einwurf geht in der Phrase dessen auf, der den Rest spricht.
  Nennt Whisper für ein Stück gar keine Zeiten, gilt sein ganzer Text als eine Phrase über das Stück. Zeiten,
  die aus einem Stück fallen, werden auf das Stück begrenzt. Früher scheiterte Whisper auf der NPU, wenn es
  sich selbst durch langes Audio an seinen Zeitangaben entlangtastete. Darum bekommt es auch hier nie mehr
  als 28 Sekunden auf einmal. Scheitert es trotzdem an einem Stück, schlägt das Meeting fehl, und
  **Erneut versuchen** ohne den Haken verarbeitet es wie bisher. Mit dem Haken lädt Lokalschrift kein zweites
  Parakeet für kurze Abschnitte.

**Sprecher und Stimmen**

- **Auto** kann die Anzahl der Sprecher weiterhin falsch treffen. Es vergleicht Stimmen über Minuten von
  Sprache, was eine Zwei-Personen-Aufnahme von 46 Minuten behoben hat, die vorher 26 Sprecher zeigte. Auf
  sieben öffentlichen englischen Meetings mit je vier Personen aus dem
  [AMI-Korpus](https://groups.inf.ed.ac.uk/ami/corpus/) fand es mit ERes2Net in sechs die vier Personen und gab
  im Mittel 91 % der Zeit, in der eine Person allein spricht, der richtigen. In einem, in dem zwei der vier
  zusammen nur ein Neuntel der Zeit sprechen, fand es nur zwei. Sehr ähnliche Stimmen können also
  verschmelzen.
- Kurze Einwürfe, die zu keiner Stimme passen, stehen im Transkript als **Nicht zugeordnet**, statt geraten
  einer Person zugeschlagen zu werden. Auf den AMI-Meetings betraf das etwa 1,3 % der Zeit, in der eine Person
  allein spricht, und davon hatte Lokalschrift vorher nur etwa ein Drittel der richtigen Person gegeben. So eine
  Zeile ist niemand: Man kann sie nicht benennen, sie bekommt keinen Stimmabdruck und keine Aufgaben.
- Das Wiedererkennen kann bei einer ähnlichen Stimme die falsche Person vorschlagen. Ein Mikrofon, das auch
  Lautsprecher aufnimmt, hört andere mit, und eine Stimme klingt am Headset anders als durch einen Anruf, am
  besten klappt es also in derselben Art von Meeting. Gemessen wurde es an erfundenen Stimmen, die so verändert
  wurden, dass sie nach einer anderen Leitung und einem anderen Raum klingen, an wenigen echten Meetings einer
  Person und an öffentlichen englischen Meetings des AMI-Korpus: Mit zehn gemerkten Personen aus drei Meetings
  bekam jede im späteren Meeting ihrer Serie den richtigen Namen, und keine der Personen, die nicht gemerkt
  waren, bekam einen Vorschlag. Die Meetings einer Serie lagen aber am selben Tag im selben Raum. Über
  verschiedene Tage, Mikrofone und deutsche Anrufe sagt das wenig, dort stimmen Stimmen weniger gut überein.

**Zusammenfassungen und Aufgaben**

- Zusammenfassungen können etwas auslassen oder Details falsch wiedergeben, prüfe also Namen, Zahlen und Daten
  am Transkript. Sie verwenden die Sprechernamen, die in dem Moment gelten, und können allgemeine Diskussion
  als Aufgaben oder Entscheidungen aufführen, besonders in langen Meetings. Ein später im Meeting geänderter
  Wert kann doppelt auftauchen, weil lange Meetings abschnittsweise gelesen werden. Eine Notiz mit einer Zahl,
  die das Modell nicht gelesen hat, ist mit „[Zahl nicht im Transkript gefunden]“ markiert, denn das kann ein
  erfundenes Datum oder ein erfundener Betrag sein.
- Eine Zusammenfassung dauert bei einem kurzen Meeting unter einer Minute und bei einer Stunde Sprache mehrere
  Minuten, und das Sprachmodell braucht währenddessen mehrere GB zusätzlichen Arbeitsspeicher.
- Die Aufgabenliste ist nur so gut wie die Zusammenfassung: Das Modell kann eine Aufgabe übersehen, der
  falschen Person zuordnen oder etwas aufführen, das keine Aufgabe ist. Eine Frist wird nur nach „bis“ oder
  „spätestens“ erkannt und bleibt sonst im Text. Lokalschrift unterscheidet Aufgaben, indem es ihre Wörter
  vergleicht. Es kann also zwei ähnliche Aufgaben einer Person für eine halten oder eine umformulierte für eine
  neue.

**Aufnahme und Import**

- Der Import liest WAV, MP3, AAC/M4A, FLAC, Ogg Vorbis, AIFF und CAF sowie MP4, MKV oder WebM mit diesen
  Codecs. **Opus und WMA werden nicht unterstützt**, was die meisten Browser- und WebM-Aufnahmen ausschließt.
  Beschädigte Stellen einer Datei werden zu Stille, damit die Zeiten stimmen. Der Import schlägt fehl, wenn
  mehr als ein Zehntel des Audios beschädigt ist.
- Das Angebot, ein Meeting aufzunehmen, erkennt nur die Teams-App, nicht Teams im Browser. Alles in Teams, was
  das Mikrofon öffnet, etwa ein Gerätetest oder ein Einzelanruf, zählt ebenfalls als Meeting.
- Solange die Frage zur Meeting-Aufnahme zu sehen ist, startet **Strg rechts kein Diktat**, auch wenn es deine
  Diktiertaste ist: Ein Druck beantwortet die Frage. Läuft gerade ein umgeschaltetes Diktat, stoppst du es in
  dieser Zeit mit Escape, das es verwirft, oder du wartest, bis die Frage weg ist. Die Frage erscheint auf dem
  Bildschirm, auf dem der Mauszeiger ist, und nicht unbedingt dort, wo Teams läuft.
- Das Erkennen der Stummschaltung in Teams hängt vom Wortlaut in Teams ab: Nach einem Teams-Update oder in
  einer anderen Sprache von Teams kann Lokalschrift den Schalter nicht mehr finden, und dann nimmt es dein
  Mikrofon weiter auf, statt zu raten. Ohne Meeting-Fenster, etwa wenn Teams nur im Infobereich läuft, findet
  es ihn ebenfalls nicht. Andere Anruf-Apps erkennt es gar nicht, dort hilft **Mikrofon stummschalten**.
- Audiogeräte werden beim Start einer Aufnahme gewählt. Wechselst du während eines Meetings dein Standardgerät,
  zieht die Aufnahme nicht mit um.
- Über Remotedesktop funktioniert das Mikrofon nur, wenn der Client es umleitet. Ohne Mikrofon nimmt
  Lokalschrift nur den Systemton auf und warnt dich.

**Fenster**

- Das Fenster zeichnet mit DirectX und braucht einen Grafiktreiber, der DirectX 10.1 oder neuer kann. Fehlt
  er, etwa in manchen virtuellen Maschinen, öffnet sich das Fenster nicht, und eine Benachrichtigung sagt
  das. Diktat, Aufnahme und das Symbol neben der Uhr funktionieren trotzdem weiter.
- Eine Rückfrage oder Meldung im Fenster, etwa vor dem Löschen, musst du erst beantworten, bevor sich im
  Fenster wieder etwas anklicken lässt.
- Die Textfelder haben kein Kontextmenü. Ausschneiden, Kopieren und Einfügen gehen mit Strg+X, Strg+C und
  Strg+V.

## Bauen

Du brauchst Docker und für das Installationsprogramm [Inno Setup 6](https://jrsoftware.org/isinfo.php)
(`winget install JRSoftware.InnoSetup`).

```powershell
powershell -ExecutionPolicy Bypass -File packaging\build.ps1
```

Das erzeugt `dist\lokalschrift-setup-<version>.exe`, etwa 70 MB. Rust kompiliert im Container in `docker/` für
`x86_64-pc-windows-gnu` mit MinGW, es ist also kein Microsoft-SDK nötig. OpenVINO, GenAI und sherpa-onnx werden
nur über ihre C-APIs genutzt und zur Laufzeit aus ihren offiziellen Builds geladen. Der erste Build dauert
einige Minuten, Crate-Cache und Build-Ausgabe bleiben in Docker-Volumes.

Das Fenster nutzt gpui. Dessen Windows-Teil liegt angepasst in `vendor/gpui-pre-windows`, weil er seine
Shader sonst beim Bauen mit `fxc.exe` aus dem Windows-SDK übersetzen würde, was im Container nicht geht. Die
übersetzten Shader liegen deshalb bei. Nur wer gpui aktualisiert, braucht einmal das Windows-SDK, um sie mit
`vendor\compile-shaders.ps1` neu zu erzeugen, siehe [vendor/README.md](vendor/README.md).

Für einen einzelnen Cargo-Befehl, etwa einen Debug-Build:

```powershell
powershell -ExecutionPolicy Bypass -File docker\cargo.ps1 build
```

Um einen Build auf einem anderen Rechner zu prüfen, führe dies aus und lies den JSON-Bericht. Es öffnet kein
Mikrofon:

```powershell
& "$env:ProgramFiles\Lokalschrift\lokalschrift.exe" --self-test report.json speech.wav
```

Vor dem Weitergeben: Signiere Installationsprogramm und exe, sonst warnt SmartScreen die Nutzer, und prüfe die
Lizenzen in `THIRD-PARTY-NOTICES.txt`, das bei jedem Build erzeugt wird.

## Testen

Die Tests kompilieren im Container und laufen hier, weil sie Windows-APIs wie DPAPI nutzen:

```powershell
powershell -ExecutionPolicy Bypass -File docker\test.ps1
```

Jeder Pull Request und jeder Push nach `main` durchläuft auf GitHub den Workflow **Test**. Er prüft die
Formatierung mit rustfmt, lässt clippy laufen, bei dem jede Warnung als Fehler zählt, und führt die Tests unter
Windows aus. clippys Warnungen siehst du lokal mit `docker\cargo.ps1 clippy --all-targets`.

Tests, die echte Geräte oder Daten brauchen, werden standardmäßig übersprungen. Um sie auszuführen, nutze
`docker\test.ps1 --ignored`. Das öffnet das Mikrofon, nimmt Systemton auf und ändert kurz die Zwischenablage.
Einer davon braucht außerdem `LOKALSCHRIFT_COMPAT_DIR`, einen Datenordner aus einer Python-Version.

Wie gut Sprecher getrennt und wiedererkannt werden, misst `model_check measure` an öffentlichen Aufnahmen mit
bekannter Antwort, siehe [docs/measuring-speakers.md](docs/measuring-speakers.md).

## Veröffentlichen

Setze die neue `version` in `Cargo.toml`, führe `docker\cargo.ps1 check` aus, um `Cargo.lock` zu
aktualisieren, committe beides nach `main` und pushe ein passendes Tag, etwa für 1.6.0:

```bash
git tag v1.6.0
git push origin v1.6.0
```

GitHub Actions kompiliert dann im Docker-Container unter Linux, führt die Tests unter Windows aus, baut das
Installationsprogramm, prüft, ob die App startet, und veröffentlicht ein Release mit dem Installationsprogramm
und seiner SHA-256-Prüfsumme. Tags, die nicht auf `main` liegen, lehnt es ab. Um ohne Release zu bauen, starte
**Build and release** von Hand im Tab Actions und lade das Artefakt herunter. Dieser Workflow signiert die exe
nicht.

Damit niemand mit Push-Rechten allein veröffentlichen kann, schütze `v*`-Tags mit einem Repository-Ruleset oder
füge über eine Deployment-Umgebung einen vorgeschriebenen Reviewer hinzu.

## Lizenz

Lokalschrift steht unter der [Apache-Lizenz 2.0](LICENSE), Copyright 2026 Kilian von Pflugk. Die Modelle, die
Lokalschrift herunterlädt, haben eigene Lizenzen: Parakeet und TitaNet CC BY 4.0, Whisper MIT, Qwen3,
3D-Speaker und OpenVINO Apache 2.0. Die Lizenzen der mitgelieferten Bibliotheken stehen in
`THIRD-PARTY-NOTICES.txt`.
