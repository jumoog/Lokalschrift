# Sprechertrennung und Wiedererkennen messen

`model_check measure` prüft die Sprechertrennung und die Vorschläge von Lokalschrift an Aufnahmen, deren Antwort bekannt ist. Die Ausgabe enthält nur Zahlen. Aufnahmen gehören nicht ins Repo und werden nicht mit Lokalschrift ausgeliefert. Nimm nur öffentliche oder künstliche Aufnahmen.

## Ordner vorbereiten

```text
messung/
  plan.txt          welche Aufnahme welche Rolle hat
  audio/NAME.wav    die Aufnahmen
  turns/NAME.txt    wer wann spricht, je Zeile: person start ende (in Sekunden)
  words/NAME.txt    optional: jedes Wort als Zeile im selben Format
```

`plan.txt` hat eine Zeile pro Aufnahme:

- `learn NAME`: Die Personen dieser Aufnahme gelten als gemerkt.
- `check NAME`: Prüft diese Aufnahme gegen die Gemerkten. Personen, die nicht gemerkt sind, sollen keinen Vorschlag bekommen.

## Mit dem AMI-Korpus

Das [AMI-Korpus](https://groups.inf.ed.ac.uk/ami/corpus/) steht unter CC BY 4.0 und hat Serien von Meetings mit denselben vier Personen. Bisher gemessen wurde mit:

```text
learn IS1009a
learn TS3003a
learn ES2008a
check IS1009c
check TS3003c
check ES2008c
check EN2002a
```

1. Lade die `Mix-Headset`-Aufnahmen aus dem `amicorpus`-Spiegel nach `audio/`, etwa `IS1009a/audio/IS1009a.Mix-Headset.wav`, und nenne sie `NAME.wav`.
2. Entpacke `ami_public_manual_1.6.2.zip` nach `ann/`.
3. Erzeuge die Sprecherangaben: `python docs/ami_turns.py IS1009a IS1009c ...` im Ordner `messung/`.

Mit `words/` hören die Stimmabdrücke wie in Lokalschrift nur echte Sprache, ohne Sprachmodell. Ohne `words/` hören sie alle Abschnitte. Wörter aus einer Mitschrift sind dabei nur ein Ersatz für das, was das Sprachmodell schreiben würde.

## Messen

```powershell
$env:LOKALSCHRIFT_RUNTIME = "$PWD\dist\runtime"   # im Ordner des Repos
$env:LOKALSCHRIFT_SPEAKER_MODEL = "eres2net"
model_check measure messung
```

Die Modelle kommen aus dem Datenordner von Lokalschrift. Setze `LOCALAPPDATA` auf einen eigenen Ordner, damit die Messung deine echten Daten nicht berührt.

## Was die Zahlen bedeuten

- **`N people, M speakers`:** Personen laut Antwort und Sprecher, die Lokalschrift gefunden hat.
- **`% right`:** Anteil der Zeit, in der genau eine Person spricht und der richtige Sprecher zugeordnet ist. Jeder Sprecher steht dabei für höchstens eine Person.
- **`% given to nobody`:** Anteil derselben Zeit ohne Sprecher.
- **`suggestions`:** Die Vorschläge von Lokalschrift pro Sprecher ab 10 s Sprache. `right` ist der richtige Name, `wrong` ein falscher, `missing` keiner, obwohl die Person gemerkt ist. `stranger_named` und `stranger_quiet` zählen Personen, die nicht gemerkt sind, mit und ohne Vorschlag.
- **`each person left out`:** Dasselbe, wobei jede Person einmal aus dem Gemerkten genommen wird. Das ist der schwere Fall für falsche Vorschläge.

## Whispers Zeitangaben messen

`model_check phrases messung [sprache]` prüft, ob sich ein Transkript erst schreiben und danach nach Sprechern
teilen ließe. Whisper bekommt dabei jede Aufnahme in Stücken bis 28 s, wie heute lange Abschnitte, und gibt zu
jeder Phrase Anfang und Ende an. Diese Zeiten werden mit `words/NAME.txt` verglichen, `words/` ist hier also
Pflicht. Für AMI ist die Sprache `en`, die Voreinstellung. Lokalschrift selbst schreibt immer Deutsch.

```powershell
$env:LOKALSCHRIFT_RUNTIME = "$PWD\dist\runtime"
model_check phrases messung en
```

Whisper läuft auf der NPU, wenn es eine gibt, sonst auf der CPU. Die Ausgabe enthält nur Zahlen, pro Aufnahme:

- **`pieces`:** Stücke insgesamt, davon `not speech` (übersprungen wie in Lokalschrift), `failed` (Whisper
  meldete einen Fehler, die Meldung steht darüber) und `without phrases` (Text ohne Zeitangaben).
- **`impossible times`:** Phrasen, die rückwärts laufen, aus ihrem Stück fallen oder vor der vorigen beginnen.
- **`starts off by`, `ends`:** Abstand zum nächsten bekannten Wortanfang bzw. Wortende, Median und 90 %.
- **`% of words to the right person`:** Jedes bekannte Wort gehört zur Phrase, in deren Zeit seine Mitte liegt,
  und die Phrase zu der Person, von der die meisten ihrer Wörter stammen. Das ist die Obergrenze für das Teilen
  nach Phrasen, selbst wenn die Sprechertrennung perfekt wäre.
- **`% in no phrase`:** Wörter, die keine Phrase abdeckt.
- **`% of phrases mixed`:** Phrasen mit mindestens zwei Wörtern einer anderen Person. Diese müsste ein
  Transkript als zu prüfen zeigen.
- **`took`:** Rechenzeit von Whisper. Zum Vergleich ohne Zeitangaben dient `transcribe-list` mit
  `LOKALSCHRIFT_SPEECH_MODEL=whisper`.

Brauchbar wäre der Weg, wenn kein Stück scheitert, kaum Zeiten unmöglich sind und deutlich über 90 % der Wörter
bei der richtigen Person landen. AMI hat viele kurze Einwürfe wie „yeah“ mitten in fremden Sätzen. Die zählen hier
gegen jede Phrase, in die sie fallen, auch wenn Lokalschrift sie heute ebenfalls nur als eigenen Abschnitt fände,
wenn die Sprechertrennung sie erkennt.

## Grenzen

AMI ist Englisch über Headset im selben Raum, und die Meetings einer Serie liegen meist am selben Tag. Über deutsche Sprache, Anrufe und andere Tage oder Mikrofone sagt diese Messung nichts. Zwölf Personen sind außerdem nur eine kleine Stichprobe.
