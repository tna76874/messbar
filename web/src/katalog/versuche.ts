// The experiment catalogue. All texts are our own. Sample files of other
// programs are not part of Messbar: the user can load a package with them
// (paket.ts), which names the experiments its files belong to by `id`.

export type Fach = "Physik" | "Chemie" | "Biologie" | "Technik";

export interface Groesse {
  name: string;
  /** Accepted channel units, see `normEinheit`. */
  einheiten: string[];
  /** What to plug in, in plain words. */
  sensor: string;
  /** Extra condition on the channel name where the unit is ambiguous. */
  kanal?: RegExp;
}

export type Messung =
  /** Record over time and stop after `dauer` seconds. */
  | { art: "zeit"; intervall: number; dauer: number }
  /** Like `zeit`, shown as second quantity over the first. */
  | { art: "xy"; intervall: number; dauer: number }
  /** Type in x, take over the current reading, next point. */
  | { art: "punkte"; x: string; einheit: string; beispiel: string }
  /** Not measurable with Messbar yet; the originals can be viewed. */
  | { art: "ansehen"; fehlt: string };

export interface Versuch {
  id: string;
  titel: string;
  fach: Fach;
  thema: string;
  ziel: string;
  groessen: Groesse[];
  messung: Messung;
  aufbau: string[];
  auswertung: string;
  vorsicht?: string;
  /** The sensor moves along: wireless only. */
  kabellos?: boolean;
  unterschied?: string;
}

const WEG: Groesse = { name: "Abstand", einheiten: ["m", "cm", "mm"], sensor: "Bewegungssensor (Ultraschall)" };
const KRAFT: Groesse = { name: "Kraft", einheiten: ["N", "mN"], sensor: "Kraftsensor" };
const BESCHL: Groesse = { name: "Beschleunigung", einheiten: ["m/s²"], sensor: "Beschleunigungssensor" };
const TEMP: Groesse = { name: "Temperatur", einheiten: ["°C", "K"], sensor: "Temperaturfühler" };
const DRUCK: Groesse = { name: "Druck", einheiten: ["kPa", "hPa", "mbar", "bar", "atm"], sensor: "Gasdrucksensor" };
const SPANNUNG: Groesse = { name: "Spannung", einheiten: ["V", "mV"], sensor: "Spannungseingang oder Spannungssensor" };
const STROM: Groesse = { name: "Stromstärke", einheiten: ["A", "mA"], sensor: "Stromeingang oder Stromsensor" };
const PH: Groesse = { name: "pH-Wert", einheiten: ["", "pH"], sensor: "pH-Elektrode", kanal: /\bpH\b/i };
const LEITF: Groesse = { name: "Leitfähigkeit", einheiten: ["µS/cm", "mS/cm"], sensor: "Leitfähigkeitssensor" };
const LICHT: Groesse = { name: "Beleuchtungsstärke", einheiten: ["lx", "klx"], sensor: "Lichtsensor" };
const BFELD: Groesse = { name: "Magnetfeld", einheiten: ["mT", "T"], sensor: "Magnetfeldsensor" };
const CO2: Groesse = { name: "CO₂-Gehalt", einheiten: ["ppm", "ppt", "%"], sensor: "CO₂-Sensor", kanal: /co2|co₂|kohlen|carbon/i };
const PULS: Groesse = { name: "Herzfrequenz", einheiten: ["bpm", "1/min"], sensor: "Herzfrequenzsensor" };
const KOERPER: Groesse = { name: "Körperspannung", einheiten: ["mV"], sensor: "EKG-/EMG-Sensor mit Klebeelektroden" };
const FARBE: Groesse = { name: "Transmission", einheiten: ["%", "%T"], sensor: "Kolorimeter", kanal: /trans/i };

const zeit = (intervall: number, dauer: number): Messung => ({ art: "zeit", intervall, dauer });
const xy = (intervall: number, dauer: number): Messung => ({ art: "xy", intervall, dauer });
const punkte = (x: string, einheit: string, beispiel: string): Messung => ({ art: "punkte", x, einheit, beispiel });
const ansehen = (fehlt: string): Messung => ({ art: "ansehen", fehlt });

const LICHTSCHRANKE = "Lichtschranken werden noch nicht unterstützt.";
const SCHNELL = "Dafür sind sehr schnelle Messreihen nötig (Oszilloskop-Betrieb), die noch fehlen.";
const ZAEHLROHR = "Zählrohre und Impulshöhen-Messung werden noch nicht unterstützt.";
const SCHUTZBRILLE = "Schutzbrille tragen.";

export const VERSUCHE: Versuch[] = [
  // ------------------------------------------------------------ Mechanik
  {
    id: "geneigte-bahn", titel: "Wagen auf der geneigten Bahn", fach: "Physik", thema: "Mechanik",
    ziel: "Wie ändern sich Weg und Geschwindigkeit, wenn ein Wagen bergab rollt?",
    groessen: [WEG], messung: zeit(0.05, 5),
    aufbau: [
      "Bahn leicht schräg stellen, Bewegungssensor ans obere Ende.",
      "Wagen etwa 20 cm vor den Sensor halten.",
      "Messung starten, dann den Wagen loslassen. Am Ende auffangen."],
    auswertung: "Der Weg wächst immer schneller: Das Diagramm ist ein Parabelstück, die Beschleunigung ist gleichbleibend.",
    unterschied: "Der Weg lässt sich mit Ultraschall messen oder mit Speichenrad und Lichtschranke. Messbar nutzt Ultraschall.",
  },
  {
    id: "weg-zeit-nachlaufen", titel: "Ein Weg-Zeit-Diagramm laufen", fach: "Physik", thema: "Mechanik",
    ziel: "Welche Bewegung gehört zu welchem Diagramm? Mit dem eigenen Körper ausprobieren.",
    groessen: [WEG], messung: zeit(0.1, 10),
    aufbau: [
      "Bewegungssensor in Brusthöhe auf einen Tisch stellen, davor 4 m Platz schaffen.",
      "Etwa 1 m vor den Sensor stellen.",
      "Messung starten: langsam weggehen, stehen bleiben, schnell zurückkommen."],
    auswertung: "Weggehen: Linie steigt. Stehen: waagrecht. Schneller gehen: steiler.",
  },
  {
    id: "ballwurf", titel: "Ball hochwerfen", fach: "Physik", thema: "Mechanik",
    ziel: "Wie bewegt sich ein Ball, der senkrecht hochgeworfen wird? Was passiert mit seiner Energie?",
    groessen: [WEG], messung: zeit(0.03, 5),
    aufbau: [
      "Bewegungssensor auf den Boden legen, Blick nach oben, Schutzgitter darüber.",
      "Ball etwa 50 cm über den Sensor halten.",
      "Messung starten, Ball senkrecht hochwerfen und wieder fangen. Hände danach sofort weg."],
    auswertung: "Die Höhe ergibt eine nach unten offene Parabel. Am höchsten Punkt ist die Geschwindigkeit null, die Beschleunigung bleibt überall etwa 9,8 m/s² nach unten.",
    vorsicht: "Der Ball darf nicht auf den Sensor fallen.",
  },
  {
    id: "luftwiderstand", titel: "Fallen mit Luftwiderstand", fach: "Physik", thema: "Mechanik",
    ziel: "Warum fällt ein Papierfilter irgendwann nicht mehr schneller?",
    groessen: [WEG], messung: zeit(0.05, 4),
    aufbau: [
      "Bewegungssensor in etwa 2 m Höhe befestigen, Blick nach unten (oder auf den Boden, Blick nach oben).",
      "Einen Kaffeefilter 50 cm vom Sensor entfernt halten.",
      "Messung starten, Filter loslassen. Danach mit 2, 3, 4 ineinander gesteckten Filtern wiederholen."],
    auswertung: "Der letzte Teil der Linie ist gerade: Der Filter fällt mit gleichbleibender Endgeschwindigkeit. Mehr Filter fallen schneller.",
  },
  {
    id: "lichtschranken", titel: "Freier Fall und Bewegungen mit Lichtschranken", fach: "Physik", thema: "Mechanik",
    ziel: "Zeiten sehr genau messen: Fallbeschleunigung, Geschwindigkeit, Pendeldauer.",
    groessen: [], messung: ansehen(LICHTSCHRANKE),
    aufbau: [], auswertung: "Der Streifenabstand geteilt durch die Zeit zwischen zwei Unterbrechungen ergibt die Geschwindigkeit.",
    unterschied: "Beide Hersteller lassen eine Leiter mit gleichmäßigen Streifen durch die Lichtschranke fallen. Nur die Bezeichnung ist verschieden (g-Leiter, Picket Fence).",
  },
  {
    id: "newton-2", titel: "Kraft und Beschleunigung", fach: "Physik", thema: "Mechanik",
    ziel: "Wie hängen Kraft, Masse und Beschleunigung zusammen?",
    groessen: [KRAFT, BESCHL], messung: xy(0.02, 10),
    aufbau: [
      "Kraftsensor und Beschleunigungssensor fest auf einem Wagen anbringen, Pfeile in Fahrtrichtung.",
      "Wagen am Haken des Kraftsensors anfassen.",
      "Messung starten, Wagen 10 Sekunden lang vor und zurück bewegen."],
    auswertung: "Die Punkte liegen auf einer Geraden durch null: Doppelte Kraft, doppelte Beschleunigung. Die Steigung ist 1/Masse.",
    unterschied: "Zwei Wege: Kraft und Beschleunigung gleichzeitig am Wagen messen (so macht es Messbar), oder den Wagen mit bekannten Gewichten ziehen und den Weg messen.",
  },
  {
    id: "newton-3", titel: "Kraft und Gegenkraft", fach: "Physik", thema: "Mechanik",
    ziel: "Zwei ziehen aneinander: Wer zieht stärker?",
    groessen: [KRAFT, KRAFT], messung: zeit(0.05, 10),
    aufbau: ["Zwei Kraftsensoren mit den Haken verbinden, je einer pro Hand oder Person.", "Messung starten und unterschiedlich stark ziehen."],
    auswertung: "Beide Kräfte sind in jedem Moment gleich groß.",
  },
  {
    id: "reibung", titel: "Haftreibung und Gleitreibung", fach: "Physik", thema: "Mechanik",
    ziel: "Welche Kraft braucht man, um einen Klotz loszureißen, und welche, um ihn weiterzuziehen?",
    groessen: [KRAFT], messung: zeit(0.02, 10),
    aufbau: [
      "Kraftsensor mit einer Schnur an einen Holzklotz binden, Schnur waagrecht.",
      "Messung starten. Erst 2 Sekunden locker lassen, dann langsam immer stärker ziehen.",
      "Wenn der Klotz rutscht: gleichmäßig weiterziehen."],
    auswertung: "Die Spitze ist die größte Haftreibung, der flache Teil danach die Gleitreibung. Sie ist kleiner.",
    unterschied: "Eine Teilaufgabe bestimmt die Gleitreibung ohne Kraftsensor aus dem Abbremsen (Bewegungssensor).",
  },
  {
    id: "federpendel", titel: "Federpendel", fach: "Physik", thema: "Schwingungen",
    ziel: "Wie schwingt eine Masse an einer Feder?",
    groessen: [WEG], messung: zeit(0.05, 10),
    aufbau: [
      "Feder an ein Stativ hängen, Massestück unten anhängen.",
      "Bewegungssensor unter das Massestück legen, mindestens 30 cm Abstand.",
      "Masse etwa 5 cm auslenken und loslassen, dann Messung starten."],
    auswertung: "Es entsteht eine Sinuskurve. Der Abstand zweier Spitzen ist die Schwingungsdauer; sie hängt von der Masse ab, nicht von der Auslenkung.",
    unterschied: "Weg über Ultraschall oder über einen Seilzug-Wegaufnehmer; das Diagramm ist dasselbe. Einige Originale vergleichen mit einem berechneten Modell und verschiedener Reibung.",
  },
  {
    id: "drehpendel", titel: "Stabpendel und Reversionspendel", fach: "Physik", thema: "Schwingungen",
    ziel: "Pendel mit großer Auslenkung, gekoppelte Pendel, Fallbeschleunigung aus der Pendeldauer.",
    groessen: [], messung: ansehen("Drehbewegungssensoren werden noch nicht unterstützt."),
    aufbau: [], auswertung: "Bei großer Auslenkung dauert eine Schwingung länger. Gekoppelte Pendel tauschen ihre Energie hin und her.",
  },
  {
    id: "kraftstoss", titel: "Kraftstoß", fach: "Physik", thema: "Mechanik",
    ziel: "Was passiert mit der Kraft während eines kurzen Stoßes?",
    groessen: [KRAFT], messung: zeit(0.005, 5),
    aufbau: [
      "Kraftsensor am Ende der Bahn befestigen, mit Feder oder Gummiband davor.",
      "Messung starten und den Wagen sanft gegen den Sensor rollen lassen."],
    auswertung: "Die Fläche unter der Kraftkurve ist gleich der Änderung des Impulses.",
    unterschied: "Alternativ werden die Beschleunigungen beider Stoßpartner gemessen.",
  },
  {
    id: "stoss", titel: "Elastischer und unelastischer Stoß", fach: "Physik", thema: "Mechanik",
    ziel: "Bleiben Impuls und Energie erhalten, wenn zwei Wagen zusammenstoßen?",
    groessen: [WEG, WEG], messung: zeit(0.05, 5),
    aufbau: [
      "Je einen Bewegungssensor an beide Enden der Bahn stellen, Blick zur Mitte.",
      "Einen Wagen in die Mitte stellen, den anderen an ein Ende.",
      "Messung starten und den äußeren Wagen anstoßen. Einmal mit Magneten oder Federn, einmal mit Klettband."],
    auswertung: "Der Gesamtimpuls bleibt immer gleich. Die Bewegungsenergie bleibt nur beim elastischen Stoß erhalten.",
    unterschied: "Geschwindigkeiten aus Ultraschall-Wegmessung (so macht es Messbar) oder aus Dunkelzeiten zweier Lichtschranken. Eine Variante stößt Drehkörper statt Wagen.",
  },
  {
    id: "zentripetalkraft", titel: "Zentripetalkraft", fach: "Physik", thema: "Mechanik",
    ziel: "Wie wächst die Kraft, wenn sich etwas schneller im Kreis dreht?",
    groessen: [KRAFT], messung: punkte("Drehfrequenz", "Hz", "1,5"),
    aufbau: [
      "Drehgerät mit Kraftmessung aufbauen, Masse und Radius einstellen und notieren.",
      "Drehzahl einstellen, warten bis die Kraft ruhig ist.",
      "Drehfrequenz eintippen und den Wert übernehmen. Mit 5 weiteren Drehzahlen wiederholen."],
    auswertung: "Doppelte Drehfrequenz ergibt vierfache Kraft: Die Punkte liegen auf einer Parabel.",
    vorsicht: "Abstand zum drehenden Aufbau halten, lose Teile sichern.",
  },
  {
    id: "plattenteller", titel: "Beschleunigung auf dem Plattenteller", fach: "Physik", thema: "Mechanik",
    ziel: "Wie hängt die Zentripetalbeschleunigung vom Abstand zur Mitte ab?",
    kabellos: true, groessen: [BESCHL], messung: punkte("Abstand zur Mitte", "cm", "10"),
    aufbau: [
      "Kabellosen Beschleunigungssensor auf den Plattenteller legen, Pfeil zur Mitte.",
      "Teller drehen lassen, warten bis der Wert ruhig ist.",
      "Abstand eintippen und den Wert übernehmen. Für 5 weitere Abstände wiederholen."],
    auswertung: "Bei gleicher Drehzahl wächst die Beschleunigung gleichmäßig mit dem Abstand.",
    unterschied: "Verwandt mit „Zentripetalkraft“: Hier wird die Beschleunigung gemessen, dort die Kraft.",
  },
  {
    id: "beschleunigung-alltag", titel: "Beschleunigung im Alltag", fach: "Physik", thema: "Mechanik",
    ziel: "Welche Beschleunigungen treten beim Springen, im Aufzug oder auf dem Fahrrad auf?",
    groessen: [BESCHL], messung: zeit(0.02, 20),
    aufbau: ["Beschleunigungssensor fest an Gürtel oder Gerät anbringen.", "Messung starten und die Bewegung ausführen."],
    auswertung: "Beim freien Fall fällt der Wert der senkrechten Achse auf etwa null, bei der Landung steigt er stark an.",
  },
  // ------------------------------------------------------------ Akustik
  {
    id: "toene", titel: "Töne, Klänge und Schwebungen", fach: "Physik", thema: "Akustik",
    ziel: "Wie sieht ein Ton aus und was hört man, wenn zwei fast gleiche Töne zusammenklingen?",
    groessen: [], messung: ansehen(SCHNELL),
    aufbau: [], auswertung: "Hohe Töne schwingen schneller, laute stärker. Bei einer Schwebung schwillt die Lautstärke regelmäßig an und ab.",
    unterschied: "Gleiches Vorgehen bei beiden Herstellern: Mikrofon und schnelle Messreihe, danach Frequenzanalyse.",
  },
  {
    id: "schallgeschwindigkeit", titel: "Schallgeschwindigkeit", fach: "Physik", thema: "Akustik",
    ziel: "Wie schnell ist der Schall in Luft und in Metall?",
    groessen: [], messung: ansehen(SCHNELL),
    aufbau: [], auswertung: "In Luft sind es bei 20 °C etwa 343 m/s, in Metall mehrere Tausend.",
    unterschied: "Entweder wird das Echo in einem Rohr mit einem Mikrofon gemessen oder die Laufzeit zwischen zwei Aufnehmern.",
  },
  // ------------------------------------------------------------ Wärme
  {
    id: "abkuehlung", titel: "Heißes Wasser kühlt ab", fach: "Physik", thema: "Wärme",
    ziel: "Wie schnell kühlt ein Becher heißes Wasser ab?",
    groessen: [TEMP], messung: zeit(2, 1200),
    aufbau: ["Becher mit heißem Wasser füllen.", "Temperaturfühler hineinstellen und 30 Sekunden warten.", "Messung starten. Sie endet nach 20 Minuten von selbst."],
    auswertung: "Am Anfang fällt die Temperatur schnell, dann immer langsamer. Sie nähert sich der Raumtemperatur.",
    vorsicht: "Heißes Wasser: Verbrühungsgefahr.",
  },
  {
    id: "energieumwandlung", titel: "Aus Arbeit wird Wärme", fach: "Physik", thema: "Wärme",
    ziel: "Wie viel wärmer wird ein Metallkörper durch Reibung oder durch elektrischen Strom?",
    groessen: [TEMP], messung: zeit(1, 300),
    aufbau: ["Temperaturfühler in den Metallkörper stecken.", "Messung starten.", "Gleichmäßig kurbeln beziehungsweise den Heizstrom einschalten."],
    auswertung: "Temperaturanstieg mal Wärmekapazität ergibt die zugeführte Energie.",
    unterschied: "Zwei Varianten: mechanisch (Kurbel mit Reibband) und elektrisch (Heizwicklung).",
  },
  {
    id: "strahlung-farben", titel: "Schwarz oder weiß in der Sonne", fach: "Physik", thema: "Wärme",
    ziel: "Welche Oberfläche wird unter einer Lampe wärmer?",
    groessen: [TEMP, TEMP], messung: zeit(2, 600),
    aufbau: [
      "Zwei Temperaturfühler verwenden: einen unter schwarzes, einen unter weißes Papier (oder in Sand und in Wasser).",
      "Lampe in gleichem Abstand darüber stellen.",
      "Messung starten und die Lampe einschalten."],
    auswertung: "Dunkle Flächen nehmen mehr Strahlung auf und werden wärmer. Wasser erwärmt sich langsamer als Sand.",
    vorsicht: "Lampe wird heiß.",
  },
  {
    id: "treibhaus", titel: "Treibhauseffekt im Modell", fach: "Physik", thema: "Wärme",
    ziel: "Warum wird es unter Glas oder mit CO₂ wärmer?",
    groessen: [TEMP, TEMP], messung: zeit(2, 900),
    aufbau: ["Zwei gleiche Gefäße mit je einem Temperaturfühler unter dieselbe Lampe stellen.", "Eines abdecken (oder mit CO₂ füllen).", "Messung starten und die Lampe einschalten."],
    auswertung: "Im abgedeckten Gefäß steigt die Temperatur höher.",
    unterschied: "Eine Variante misst zusätzlich, wie viel Strahlung verschiedene Gase durchlassen.",
  },
  // ------------------------------------------------------------ Elektrizität
  {
    id: "kennlinie", titel: "Kennlinie: Widerstand, Glühlampe, Diode", fach: "Physik", thema: "Elektrizität",
    ziel: "Wie hängt der Strom von der Spannung ab?",
    groessen: [SPANNUNG, STROM], messung: xy(0.2, 60),
    aufbau: [
      "Netzgerät, Strommessung und Bauteil in Reihe schalten. Spannungsmessung parallel zum Bauteil.",
      "Netzgerät auf 0 V stellen. Bei einer Diode einen Schutzwiderstand einbauen.",
      "Messung starten und die Spannung langsam bis zum erlaubten Höchstwert drehen."],
    auswertung: "Widerstand: Gerade. Glühlampe: Kurve wird flacher, weil der Draht heiß wird. Diode: Strom fließt erst ab einer Schwelle.",
    vorsicht: "Nur Kleinspannung. Höchstwerte des Bauteils und des Messeingangs beachten.",
    unterschied: "Gleiches Vorgehen; ein Hersteller nimmt feste Widerstände, der andere Glühlampe, Diode, Transistor und Solarzelle.",
  },
  {
    id: "kondensator", titel: "Kondensator laden und entladen", fach: "Physik", thema: "Elektrizität",
    ziel: "Wie schnell lädt und entlädt sich ein Kondensator?",
    groessen: [SPANNUNG], messung: zeit(0.1, 60),
    aufbau: [
      "Kondensator (z. B. 100 µF) und Widerstand (z. B. 100 kΩ) in Reihe schalten. Polung beachten.",
      "Spannungsmessung parallel zum Kondensator anschließen.",
      "Kondensator an der Batterie laden, Messung starten, dann entladen."],
    auswertung: "Die Spannung fällt in gleichen Zeiten immer auf den gleichen Bruchteil. Nach der Zeit R·C sind noch 37 % übrig.",
    vorsicht: "Nur Kleinspannung. Elektrolytkondensatoren richtig herum anschließen.",
    unterschied: "Gleicher Versuch. Einige Originale messen zusätzlich den Strom oder vergleichen mit einem berechneten Modell.",
  },
  {
    id: "leistung", titel: "Elektrische Leistung und Energie", fach: "Physik", thema: "Elektrizität",
    ziel: "Wie viel Leistung nimmt ein kleiner Motor oder eine Lampe auf?",
    groessen: [SPANNUNG, STROM], messung: zeit(0.1, 30),
    aufbau: ["Strommessung in Reihe, Spannungsmessung parallel zum Verbraucher anschließen.", "Messung starten und den Gleichstrom-Verbraucher einschalten."],
    auswertung: "Leistung ist Spannung mal Stromstärke. Leistung mal Zeit ist die Energie.",
    vorsicht: "Nur Gleichstrom und Kleinspannung, niemals Netzspannung.",
  },
  {
    id: "wechselstrom", titel: "Wechselstrom, Transformator, Schwingkreis", fach: "Physik", thema: "Elektrizität",
    ziel: "Schnelle Vorgänge in Stromkreisen: Phasenverschiebung, Resonanz, Hysterese.",
    groessen: [], messung: ansehen(SCHNELL),
    aufbau: [], auswertung: "Spulen und Kondensatoren verschieben Strom und Spannung gegeneinander.",
  },
  {
    id: "magnet-abstand", titel: "Magnetfeld und Abstand", fach: "Physik", thema: "Magnetismus",
    ziel: "Wie schnell wird ein Magnet mit dem Abstand schwächer?",
    groessen: [BFELD], messung: punkte("Abstand", "cm", "3"),
    aufbau: [
      "Lineal auf den Tisch legen, Magnetfeldsensor an die Nullmarke.",
      "Magnet weit weg legen und den Sensor auf null stellen, wenn das Gerät es anbietet.",
      "Magnet auf einen Abstand legen, Abstand eintippen, Wert übernehmen. Mit 6 weiteren Abständen wiederholen."],
    auswertung: "Das Feld fällt sehr schnell ab: Bei doppeltem Abstand bleibt bei einem kleinen Magneten nur etwa ein Achtel.",
  },
  {
    id: "magnet-spule", titel: "Magnetfeld einer Spule", fach: "Physik", thema: "Magnetismus",
    ziel: "Wie hängt das Magnetfeld einer Spule vom Strom ab?",
    groessen: [BFELD], messung: punkte("Stromstärke", "A", "0,5"),
    aufbau: [
      "Magnetfeldsensor in die Mitte der Spule stecken (lange Schraubenfeder oder Spule).",
      "Strom einstellen, am Netzgerät ablesen und eintippen.",
      "Wert übernehmen, Strom ändern, wiederholen. Zwischendurch ausschalten, die Spule wird warm."],
    auswertung: "Doppelter Strom ergibt doppeltes Feld. Mehr Windungen auf gleicher Länge machen es ebenfalls stärker.",
    vorsicht: "Erlaubten Höchststrom der Spule beachten.",
  },
  {
    id: "kraft-leiter", titel: "Kraft auf einen Strom im Magnetfeld", fach: "Physik", thema: "Magnetismus",
    ziel: "Wie stark drückt ein Magnetfeld auf einen Draht, durch den Strom fließt?",
    groessen: [KRAFT], messung: punkte("Stromstärke", "A", "5"),
    aufbau: ["Leiterschleife am Kraftsensor in das Magnetfeld hängen und die Anzeige auf null stellen.", "Strom einstellen, eintippen, Wert übernehmen. Für weitere Ströme wiederholen."],
    auswertung: "Im Feld eines Magneten wächst die Kraft gleichmäßig mit dem Strom. Zwischen zwei Leitern mit demselben Strom wächst sie mit dem Quadrat.",
    vorsicht: "Große Ströme nur kurz einschalten.",
  },
  {
    id: "coulomb", titel: "Kraft zwischen geladenen Kugeln", fach: "Physik", thema: "Elektrizität",
    ziel: "Wie hängt die Kraft zwischen zwei Ladungen vom Abstand ab?",
    groessen: [KRAFT], messung: punkte("Abstand", "cm", "8"),
    aufbau: ["Eine Kugel am Kraftsensor, die andere auf einem Schlitten befestigen und beide aufladen.", "Abstand der Kugelmitten eintippen und zügig den Wert übernehmen.", "Abstand ändern und wiederholen."],
    auswertung: "Doppelter Abstand, ein Viertel der Kraft.",
    vorsicht: "Hochspannung nur aus zugelassenen Schulnetzgeräten und nur durch die Lehrkraft.",
  },
  {
    id: "induktion", titel: "Induktion", fach: "Physik", thema: "Magnetismus",
    ziel: "Wann entsteht in einer Spule eine Spannung?",
    groessen: [SPANNUNG], messung: zeit(0.02, 10),
    aufbau: ["Spule mit vielen Windungen an den Spannungseingang anschließen.", "Messung starten.", "Magnet langsam und schnell hineinschieben und herausziehen."],
    auswertung: "Spannung entsteht nur, solange sich das Magnetfeld ändert. Schneller bewegen heißt mehr Spannung. Beim Herausziehen wechselt das Vorzeichen.",
    unterschied: "Magnet von Hand bewegen (so hier) oder das Feld über einen veränderlichen Spulenstrom ändern.",
  },
  // ------------------------------------------------------------ Optik
  {
    id: "licht-abstand", titel: "Helligkeit und Abstand", fach: "Physik", thema: "Optik",
    ziel: "Wie viel dunkler wird es, wenn man sich von der Lampe entfernt?",
    groessen: [LICHT], messung: punkte("Abstand", "cm", "20"),
    aufbau: [
      "Raum abdunkeln. Kleine Lampe und Lichtsensor auf gleicher Höhe an ein Lineal stellen.",
      "Abstand einstellen, eintippen, Wert übernehmen.",
      "Mit 6 bis 8 Abständen wiederholen."],
    auswertung: "Doppelter Abstand, nur noch ein Viertel der Helligkeit.",
    unterschied: "Gleicher Versuch bei beiden Herstellern.",
  },
  {
    id: "polarisation", titel: "Polarisationsfilter", fach: "Physik", thema: "Optik",
    ziel: "Wie viel Licht kommt durch zwei gegeneinander gedrehte Filter?",
    groessen: [LICHT], messung: punkte("Winkel", "°", "30"),
    aufbau: ["Lampe, zwei Polarisationsfilter und Lichtsensor in eine Reihe stellen, Raum abdunkeln.", "Filter parallel ausrichten: Das ist 0°.", "Einen Filter in Schritten von 15° drehen, Winkel eintippen, Wert übernehmen."],
    auswertung: "Bei 90° ist es am dunkelsten. Die Kurve folgt dem Quadrat des Kosinus.",
  },
  {
    id: "reflexion", titel: "Welche Farbe reflektiert am besten?", fach: "Physik", thema: "Optik",
    ziel: "Wie viel Licht werfen verschiedene Papiere zurück?",
    groessen: [LICHT], messung: punkte("Papier Nr.", "", "1"),
    aufbau: ["Lichtsensor 5 cm über das Papier halten, Blick nach unten. Beleuchtung nicht verändern.", "Papiere durchnummerieren. Nummer eintippen, Wert übernehmen, nächstes Papier."],
    auswertung: "Alufolie oder weißes Papier als 100 % setzen und die anderen damit vergleichen.",
  },
  {
    id: "beugung-spektren", titel: "Beugung und Spektren", fach: "Physik", thema: "Optik",
    ziel: "Muster hinter einem Spalt, Farben leuchtender Gase.",
    groessen: [], messung: ansehen("Spektrometer und Wegaufnehmer werden noch nicht unterstützt."),
    aufbau: [], auswertung: "Jedes Gas leuchtet in ganz bestimmten Farben, an denen man es erkennt.",
  },
  // ------------------------------------------------------------ Atom- und Kernphysik
  {
    id: "radioaktivitaet", titel: "Radioaktive Strahlung", fach: "Physik", thema: "Atom- und Kernphysik",
    ziel: "Reichweite, Abschirmung, Halbwertszeit und Energie von Alpha-, Beta- und Gammastrahlung.",
    groessen: [], messung: ansehen(ZAEHLROHR),
    aufbau: [], auswertung: "Alphastrahlung stoppt schon Papier, Betastrahlung einige Millimeter Aluminium, Gammastrahlung wird nur geschwächt.",
    unterschied: "Mit einem Zählrohr werden nur Teilchen gezählt; mit einem Detektor lässt sich auch ihre Energie messen.",
  },
  {
    id: "roentgen", titel: "Röntgenstrahlung", fach: "Physik", thema: "Atom- und Kernphysik",
    ziel: "Bragg-Reflexion, Compton-Effekt, Material an seinem Röntgenlicht erkennen.",
    groessen: [], messung: ansehen("Röntgengeräte werden noch nicht unterstützt."),
    aufbau: [], auswertung: "Jedes Element sendet Röntgenlicht mit eigener Energie aus.",
  },
  {
    id: "franck-hertz", titel: "Franck-Hertz und Millikan", fach: "Physik", thema: "Atom- und Kernphysik",
    ziel: "Atome nehmen Energie nur in Portionen auf, Ladung gibt es nur in Portionen.",
    groessen: [], messung: ansehen("Dafür fehlt noch die Ansteuerung der Betriebsgeräte."),
    aufbau: [], auswertung: "Der Strom bricht bei Quecksilber alle 4,9 V ein.",
  },
  // ------------------------------------------------------------ Chemie
  {
    id: "boyle", titel: "Druck und Volumen (Boyle-Mariotte)", fach: "Chemie", thema: "Gase",
    ziel: "Was passiert mit dem Druck, wenn man ein Gas zusammendrückt?",
    groessen: [DRUCK], messung: punkte("Volumen", "mL", "10"),
    aufbau: ["Kolben der Spritze auf 10 mL stellen und erst dann an den Drucksensor schrauben.", "Volumen eintippen und den Wert übernehmen.", "Kolben auf 5, 7,5, 12,5, 15 und 20 mL stellen, jeweils festhalten und übernehmen."],
    auswertung: "Halbes Volumen, doppelter Druck: Druck mal Volumen bleibt gleich.",
    vorsicht: "Nicht unter 5 mL drücken, sonst springt der Schlauch ab.",
    unterschied: "Die Originale zum Heißluftmotor zeigen Druck und Volumen einer laufenden Maschine; das ist kein Boyle-Versuch, passt aber zum Thema.",
  },
  {
    id: "druck-temperatur", titel: "Druck und Temperatur eines Gases", fach: "Chemie", thema: "Gase",
    ziel: "Wie ändert sich der Druck, wenn eingeschlossene Luft warm wird?",
    groessen: [TEMP, DRUCK], messung: xy(1, 600),
    aufbau: ["Erlenmeyerkolben mit Stopfen dicht an den Drucksensor anschließen.", "Kolben und Temperaturfühler in kaltes Wasser stellen.", "Messung starten und das Wasser langsam bis etwa 60 °C erwärmen."],
    auswertung: "Die Punkte liegen auf einer Geraden. Verlängert man sie bis zum Druck null, landet man nahe −273 °C.",
    vorsicht: SCHUTZBRILLE + " Stopfen festhalten, heißes Wasser.",
  },
  {
    id: "molvolumen", titel: "Gasentwicklung: Molares Volumen", fach: "Chemie", thema: "Gase",
    ziel: "Wie viel Gas entsteht, wenn Magnesium mit Säure reagiert?",
    groessen: [DRUCK], messung: zeit(1, 300),
    aufbau: ["Magnesiumband abwiegen und in den Kolben geben, Stopfen mit Drucksensor dicht aufsetzen.", "Messung starten.", "Säure mit der Spritze zugeben und den Kolben im Wasserbad halten."],
    auswertung: "Aus dem Druckanstieg, dem Volumen und der Temperatur folgt die Stoffmenge des Gases.",
    vorsicht: SCHUTZBRILLE + " Wasserstoff ist brennbar, keine offenen Flammen. Überdruck vermeiden.",
    unterschied: "Eine Variante mit Marmor verfolgt statt des Drucks die Masse auf einer Waage.",
  },
  {
    id: "titration-ph", titel: "Säure-Base-Titration", fach: "Chemie", thema: "Säuren und Basen",
    ziel: "Wie viel Lauge neutralisiert die Säure?",
    groessen: [PH], messung: punkte("Zugegebenes Volumen", "mL", "0"),
    aufbau: [
      "Säure in ein Becherglas geben, Rührer und pH-Elektrode hineinstellen. Bürette mit Lauge füllen.",
      "Volumen 0 eintippen und den ersten Wert übernehmen.",
      "1 mL zugeben, kurz warten, gesamtes Volumen eintippen, übernehmen. In der Nähe des Sprungs nur 0,2 mL auf einmal."],
    auswertung: "Der steilste Punkt der Kurve ist der Äquivalenzpunkt. Aus seinem Volumen folgt die Konzentration der Säure.",
    vorsicht: SCHUTZBRILLE + " Säure und Lauge sind ätzend.",
    unterschied: "Gleicher Versuch. Das Volumen wird von Hand abgelesen (so hier) oder mit Tropfenzähler beziehungsweise Motorbürette erfasst.",
  },
  {
    id: "titration-leitf", titel: "Titration mit Leitfähigkeit", fach: "Chemie", thema: "Säuren und Basen",
    ziel: "Den Endpunkt einer Titration ohne Farbumschlag finden.",
    groessen: [LEITF], messung: punkte("Zugegebenes Volumen", "mL", "0"),
    aufbau: ["Lösung in ein Becherglas geben, Rührer und Leitfähigkeitssensor hineinstellen.", "Volumen 0 eintippen und übernehmen.", "Je 1 mL zugeben, warten, gesamtes Volumen eintippen, übernehmen."],
    auswertung: "Die Leitfähigkeit fällt erst und steigt dann wieder. Der Knick ist der Äquivalenzpunkt.",
    vorsicht: SCHUTZBRILLE,
    unterschied: "Einige Originale messen pH-Wert und Leitfähigkeit gleichzeitig; sie stehen auch unter „Säure-Base-Titration“.",
  },
  {
    id: "ph-haushalt", titel: "pH-Wert von Lebensmitteln und Putzmitteln", fach: "Chemie", thema: "Säuren und Basen",
    ziel: "Was ist sauer, was ist basisch?",
    groessen: [PH], messung: punkte("Probe Nr.", "", "1"),
    aufbau: ["Proben in kleine Bechergläser füllen und durchnummerieren.", "pH-Elektrode abspülen und in die Probe stellen, 20 Sekunden warten.", "Nummer eintippen, Wert übernehmen, Elektrode wieder abspülen."],
    auswertung: "Unter 7 ist sauer, über 7 basisch.",
    vorsicht: SCHUTZBRILLE + " Putzmittel niemals mischen. Proben nicht mehr essen.",
    unterschied: "Gleicher Versuch bei beiden Herstellern.",
  },
  {
    id: "leitfaehigkeit", titel: "Leitfähigkeit von Lösungen", fach: "Chemie", thema: "Lösungen",
    ziel: "Wie ändert Salz die Leitfähigkeit von Wasser?",
    groessen: [LEITF], messung: punkte("Zugabe", "Tropfen", "0"),
    aufbau: ["Destilliertes Wasser in ein Becherglas geben, Sensor hineinstellen.", "0 eintippen, ersten Wert übernehmen.", "Einen Tropfen Salzlösung zugeben, rühren, Anzahl eintippen, übernehmen. Bis 8 Tropfen."],
    auswertung: "Mehr Ionen leiten besser. Stoffe mit mehr Ionen pro Teilchen ergeben eine steilere Gerade.",
    unterschied: "Zugabe in Tropfen oder fertige Lösungen bekannter Konzentration.",
  },
  {
    id: "extinktion", titel: "Konzentration mit Licht bestimmen", fach: "Chemie", thema: "Lösungen",
    ziel: "Je dunkler die Lösung, desto mehr ist drin: Wie viel genau?",
    groessen: [FARBE], messung: punkte("Konzentration", "mol/L", "0,1"),
    aufbau: ["Fünf Lösungen bekannter Konzentration ansetzen.", "Kolorimeter mit reinem Wasser auf 100 % stellen.", "Lösung einsetzen, Konzentration eintippen, Wert übernehmen."],
    auswertung: "Extinktion = −lg(Transmission/100). Sie wächst gleichmäßig mit der Konzentration (Lambert-Beer).",
    vorsicht: SCHUTZBRILLE,
  },
  {
    id: "entfaerbung", titel: "Reaktionsgeschwindigkeit: Entfärbung", fach: "Chemie", thema: "Reaktionen",
    ziel: "Wie schnell verliert Kristallviolett in Lauge seine Farbe?",
    groessen: [FARBE], messung: zeit(2, 600),
    aufbau: ["Kolorimeter mit Wasser auf 100 % stellen.", "Farbstoff und Natronlauge mischen und sofort in die Küvette füllen.", "Küvette einsetzen und Messung starten."],
    auswertung: "Trägt man den Logarithmus der Extinktion gegen die Zeit auf, entsteht eine Gerade: Reaktion erster Ordnung.",
    vorsicht: SCHUTZBRILLE + " Natronlauge ist ätzend, Kristallviolett färbt stark.",
  },
  {
    id: "hydrolyse", titel: "Reaktionsgeschwindigkeit: Hydrolyse", fach: "Chemie", thema: "Reaktionen",
    ziel: "Wie schnell läuft eine Reaktion ab, bei der Ionen entstehen oder verschwinden?",
    groessen: [LEITF], messung: zeit(1, 450),
    aufbau: ["Lösung ins Becherglas geben, Rührer und Leitfähigkeitssensor hineinstellen.", "Messung starten.", "Zweiten Stoff zügig zugeben."],
    auswertung: "Die Leitfähigkeit ändert sich erst schnell, dann langsamer. Bei höherer Temperatur geht es schneller.",
    vorsicht: SCHUTZBRILLE,
  },
  {
    id: "endo-exotherm", titel: "Reaktion mit Wärme oder Kälte", fach: "Chemie", thema: "Reaktionen",
    ziel: "Wird es beim Mischen warm oder kalt?",
    groessen: [TEMP], messung: zeit(1, 300),
    aufbau: ["Flüssigkeit in einen Schaumstoffbecher geben, Temperaturfühler hineinstellen.", "Messung starten und 20 Sekunden warten.", "Zweiten Stoff zugeben und umrühren."],
    auswertung: "Steigt die Temperatur, ist die Reaktion exotherm. Fällt sie, ist sie endotherm.",
    vorsicht: SCHUTZBRILLE,
  },
  {
    id: "stoffmengenverhaeltnis", titel: "Das beste Mischungsverhältnis", fach: "Chemie", thema: "Reaktionen",
    ziel: "Bei welchem Verhältnis zweier Lösungen wird es am wärmsten?",
    groessen: [TEMP], messung: punkte("Volumen Lösung A", "mL", "10"),
    aufbau: ["Beide Lösungen auf dieselbe Temperatur bringen. Gesamtvolumen immer gleich halten.", "Mischen, höchste Temperatur abwarten.", "Volumen von Lösung A eintippen, Wert übernehmen. Mit anderem Verhältnis wiederholen."],
    auswertung: "Der höchste Punkt zeigt das Verhältnis, in dem beide Stoffe vollständig reagieren.",
    vorsicht: SCHUTZBRILLE,
  },
  {
    id: "schmelzen", titel: "Schmelzen und Erstarren", fach: "Chemie", thema: "Stoffe",
    ziel: "Bleibt die Temperatur beim Erstarren gleich?",
    groessen: [TEMP], messung: zeit(2, 900),
    aufbau: ["Reagenzglas mit etwas Wasser und Temperaturfühler in eine Mischung aus Eis und Salz stellen.", "Messung starten.", "Fühler leicht bewegen, bis das Wasser gefroren ist, dann in Ruhe lassen."],
    auswertung: "Während das Wasser erstarrt, bleibt die Temperatur bei 0 °C stehen: ein waagrechtes Stück in der Kurve.",
    unterschied: "Gleiche Messung mit verschiedenen Stoffen und Zielen: Erstarrungskurve, Schmelzwärme oder Gefrierpunkt mit gelöstem Salz.",
  },
  {
    id: "sieden", titel: "Wasser zum Sieden bringen", fach: "Chemie", thema: "Stoffe",
    ziel: "Wie heiß wird Wasser höchstens?",
    groessen: [TEMP], messung: zeit(2, 900),
    aufbau: ["200 mL Wasser in ein Becherglas geben, Temperaturfühler an ein Stativ hängen (nicht am Boden).", "Messung starten und erhitzen.", "Nach dem Sieden noch 2 Minuten weitermessen."],
    auswertung: "Beim Sieden steigt die Temperatur nicht weiter, obwohl weiter geheizt wird.",
    vorsicht: "Heißes Wasser und heiße Geräte: Verbrühungsgefahr.",
    unterschied: "Der Versuch „Gasbrenner“ misst stattdessen die Temperatur an verschiedenen Stellen der Flamme.",
  },
  {
    id: "verdunstung", titel: "Verdunstung kühlt", fach: "Chemie", thema: "Stoffe",
    ziel: "Welche Flüssigkeit verdunstet am schnellsten?",
    groessen: [TEMP], messung: zeit(1, 240),
    aufbau: ["Papierstreifen um die Spitze des Temperaturfühlers wickeln und mit Gummiring befestigen.", "Fühler 30 Sekunden in die Flüssigkeit stellen, Messung starten.", "Nach 15 Sekunden herausnehmen und an der Tischkante festkleben."],
    auswertung: "Je stärker die Abkühlung, desto schneller die Verdunstung und desto schwächer halten die Teilchen zusammen.",
    vorsicht: SCHUTZBRILLE + " Alkohole sind leicht entzündlich, gut lüften.",
  },
  {
    id: "brennwert", titel: "Energie in Nahrung und Brennstoff", fach: "Chemie", thema: "Reaktionen",
    ziel: "Wie viel Energie steckt in einer Nuss oder einer Kerze?",
    groessen: [TEMP], messung: zeit(1, 600),
    aufbau: ["50 mL Wasser in eine Dose füllen und an ein Stativ hängen, Temperaturfühler hinein.", "Probe wiegen, Messung starten.", "Probe anzünden und unter die Dose stellen. Danach noch einmal wiegen."],
    auswertung: "Energie = Masse des Wassers mal 4,18 J/(g·K) mal Temperaturanstieg. Geteilt durch die verbrannte Masse.",
    vorsicht: SCHUTZBRILLE + " Offene Flamme. Nussallergien beachten.",
  },
  {
    id: "uv-schutz", titel: "Was schützt vor UV-Strahlung?", fach: "Chemie", thema: "Umwelt",
    ziel: "Wie viel UV-Licht lassen Sonnencreme, Brille oder Ozon durch?",
    groessen: [{ name: "UV-Strahlung", einheiten: ["mW/m²", "W/m²"], sensor: "UV-Sensor" }], messung: punkte("Probe Nr.", "", "0"),
    aufbau: ["UV-Sensor zur Lichtquelle ausrichten und nicht mehr bewegen.", "Ohne Probe: 0 eintippen, Wert übernehmen.", "Probe (z. B. Folie mit Sonnencreme) vor den Sensor halten, Nummer eintippen, übernehmen."],
    auswertung: "Wert mit Probe geteilt durch Wert ohne Probe ergibt den durchgelassenen Anteil.",
    vorsicht: "Nie in eine UV-Lampe schauen.",
  },
  {
    id: "gaschromatographie", titel: "Gaschromatographie", fach: "Chemie", thema: "Stoffe",
    ziel: "Gemische in ihre Bestandteile trennen.",
    groessen: [], messung: ansehen("Gaschromatographen lassen sich noch nicht steuern."),
    aufbau: [], auswertung: "Jeder Stoff kommt nach seiner eigenen Zeit als Spitze an.",
  },
  // ------------------------------------------------------------ Biologie
  {
    id: "ekg", titel: "EKG", fach: "Biologie", thema: "Körper",
    ziel: "Den eigenen Herzschlag sichtbar machen.",
    groessen: [KOERPER], messung: zeit(0.01, 5),
    aufbau: ["Haut reinigen, Elektroden an beide Unterarme und ein Handgelenk kleben.", "Klemmen nach der Anleitung des Sensors anschließen.", "Ruhig sitzen, Arme ablegen, Messung starten."],
    auswertung: "Der Abstand zweier hoher Zacken ist die Zeit für einen Herzschlag. 60 geteilt durch diese Zeit ergibt den Puls.",
    vorsicht: "Nur batteriebetriebene oder dafür zugelassene Geräte verwenden. Kein Medizinprodukt, keine Diagnose.",
    unterschied: "Gleicher Versuch. Mit einem Teil der Geräte lassen sich drei Ableitungen gleichzeitig aufnehmen.",
  },
  {
    id: "emg", titel: "Muskelspannung (EMG)", fach: "Biologie", thema: "Körper",
    ziel: "Was passiert im Muskel, wenn man ihn anspannt?",
    groessen: [KOERPER], messung: zeit(0.01, 10),
    aufbau: ["Zwei Elektroden auf den Unterarmmuskel, eine auf den Ellbogen kleben.", "Messung starten, dann mehrmals kräftig zugreifen und locker lassen."],
    auswertung: "Je stärker die Anspannung, desto größer die Ausschläge.",
    vorsicht: "Nur batteriebetriebene oder dafür zugelassene Geräte verwenden.",
  },
  {
    id: "handkraft", titel: "Handkraft und Ermüdung", fach: "Biologie", thema: "Körper",
    ziel: "Wie lange kann man mit voller Kraft zudrücken?",
    groessen: [KRAFT], messung: zeit(0.1, 60),
    aufbau: ["Handkraftsensor in die Hand nehmen, Arm auf den Tisch legen.", "Messung starten und 60 Sekunden so fest wie möglich drücken."],
    auswertung: "Die Kraft lässt nach: Der Muskel ermüdet.",
  },
  {
    id: "puls", titel: "Puls und Bewegung", fach: "Biologie", thema: "Körper",
    ziel: "Wie schnell beruhigt sich der Puls nach dem Sport?",
    groessen: [PULS], messung: zeit(1, 180),
    aufbau: ["Herzfrequenzsensor anlegen oder in die Hände nehmen, warten bis ein Wert erscheint.", "Messung starten: 1 Minute ruhig stehen, 1 Minute auf der Stelle laufen, 1 Minute ausruhen."],
    auswertung: "Der Puls steigt mit etwas Verzögerung. Wer trainiert ist, erholt sich schneller.",
    vorsicht: "Nur mitmachen, wer gesund ist.",
  },
  {
    id: "blutdruck", titel: "Blutdruck", fach: "Biologie", thema: "Körper",
    ziel: "Wie misst eine Manschette den Blutdruck?",
    groessen: [{ name: "Manschettendruck", einheiten: ["mmHg"], sensor: "Blutdrucksensor mit Manschette" }], messung: zeit(0.05, 80),
    aufbau: ["Manschette am Oberarm in Herzhöhe anlegen, ruhig sitzen.", "Messung starten, zügig bis etwa 160 mmHg aufpumpen.", "Den Druck langsam von selbst abfallen lassen."],
    auswertung: "Die kleinen Schwankungen beginnen nahe dem oberen Wert, sind beim mittleren Druck am größten und enden nahe dem unteren.",
    vorsicht: "Nicht über 180 mmHg pumpen, nach 90 Sekunden Luft ablassen. Keine Diagnose.",
  },
  {
    id: "lungenvolumen", titel: "Lungenvolumen", fach: "Biologie", thema: "Körper",
    ziel: "Wie viel Luft passt in die Lunge?",
    groessen: [{ name: "Atemstrom", einheiten: ["L/s"], sensor: "Spirometer" }], messung: zeit(0.01, 30),
    aufbau: ["Frisches Mundstück und Filter aufsetzen, Nase mit der Klammer schließen.", "Messung starten, ruhig ein- und ausatmen.", "Nach 3 Atemzügen einmal ganz tief ein- und ganz ausatmen."],
    auswertung: "Die Fläche unter der Atemstrom-Kurve ist das Luftvolumen.",
    vorsicht: "Für jede Person ein eigenes Mundstück.",
  },
  {
    id: "atmung", titel: "Atmung und Atemluft", fach: "Biologie", thema: "Körper",
    ziel: "Wie viel CO₂ atmet man aus, in Ruhe und nach dem Luftanhalten?",
    groessen: [CO2], messung: zeit(4, 240),
    aufbau: ["CO₂-Sensor in eine Flasche stecken, Startwert abwarten.", "Messung starten.", "Durch einen Strohhalm einmal in die Flasche ausatmen und verschließen."],
    auswertung: "Ausgeatmete Luft enthält rund hundertmal so viel CO₂ wie frische.",
    unterschied: "Andere Originale messen den Sauerstoff oder die Atembewegung mit einem Gurt.",
  },
  {
    id: "zellatmung", titel: "Zellatmung und Fotosynthese", fach: "Biologie", thema: "Pflanzen und Zellen",
    ziel: "Verbrauchen oder erzeugen Pflanzen und Keimlinge CO₂?",
    groessen: [CO2], messung: zeit(4, 600),
    aufbau: ["Keimende Erbsen oder frische Blätter in die Messkammer geben und den CO₂-Sensor aufsetzen.", "Zwei Minuten warten, dann Messung starten.", "Bei Blättern: einmal im Hellen, einmal mit Alufolie im Dunkeln messen."],
    auswertung: "Keimlinge geben CO₂ ab. Blätter nehmen es im Licht auf und geben es im Dunkeln ab.",
  },
  {
    id: "hefe", titel: "Hefe bei der Arbeit", fach: "Biologie", thema: "Pflanzen und Zellen",
    ziel: "Welchen Zucker vergärt Hefe am schnellsten?",
    groessen: [DRUCK], messung: zeit(2, 600),
    aufbau: ["Hefe und Zuckerlösung in ein Reagenzglas geben, im Wasserbad auf etwa 38 °C halten.", "Stopfen mit Drucksensor dicht aufsetzen.", "Messung starten."],
    auswertung: "Der Druck steigt durch das entstehende CO₂. Je steiler, desto aktiver die Hefe.",
    vorsicht: "Steigt der Druck über 130 kPa, Stopfen vorsichtig lösen.",
  },
  {
    id: "warme-hand", titel: "Wer hat die wärmste Hand?", fach: "Biologie", thema: "Körper",
    ziel: "Den Temperaturfühler kennenlernen und Handtemperaturen vergleichen.",
    groessen: [TEMP], messung: zeit(0.5, 60),
    aufbau: ["Temperaturfühler auf den Tisch legen.", "Messung starten und nach 5 Sekunden die Spitze in die Faust nehmen."],
    auswertung: "Die Temperatur steigt erst schnell und nähert sich dann der Handtemperatur.",
  },
  {
    id: "koerper-reaktion", titel: "Reaktionszeit und Hautleitwert", fach: "Biologie", thema: "Körper",
    ziel: "Wie schnell reagiert der Körper?",
    groessen: [], messung: ansehen("Die nötigen Spezialsensoren werden noch nicht unterstützt."),
    aufbau: [], auswertung: "Typische Reaktionszeiten liegen bei 0,2 bis 0,3 Sekunden.",
  },
  {
    id: "wetter", titel: "Wetter und Raumklima", fach: "Biologie", thema: "Umwelt",
    ziel: "Wie ändern sich Temperatur und Luftfeuchte über den Tag?",
    groessen: [TEMP, { name: "Luftfeuchte", einheiten: ["%"], sensor: "Feuchtesensor", kanal: /feucht|humid/i }], messung: zeit(60, 86400),
    aufbau: ["Sensoren im Schatten aufstellen, nicht direkt am Fenster oder Heizkörper.", "Rechner so einstellen, dass er nicht in den Ruhezustand geht.", "Messung starten. Sie läuft 24 Stunden."],
    auswertung: "Wird es wärmer, sinkt meist die relative Luftfeuchte.",
  },
  // ------------------------------------------------------------ Technik
  {
    id: "kfz", titel: "Kfz-Technik: Zündung, Motorsteuerung, CAN-Bus", fach: "Technik", thema: "Kfz",
    ziel: "Signale im Auto lesen und verstehen.",
    groessen: [], messung: ansehen(SCHNELL),
    aufbau: [], auswertung: "Zündwinkel und Einspritzzeit werden ständig an Drehzahl und Last angepasst.",
  },
  {
    id: "antennen", titel: "Antennen und Mikrowellen", fach: "Technik", thema: "Nachrichtentechnik",
    ziel: "In welche Richtung strahlt eine Antenne?",
    groessen: [], messung: ansehen("Der Antennendrehtisch wird noch nicht unterstützt."),
    aufbau: [], auswertung: "Je mehr Elemente eine Yagi-Antenne hat, desto stärker bündelt sie.",
  },
  {
    id: "signaltechnik", titel: "Digitaltechnik und Regelung", fach: "Technik", thema: "Elektronik",
    ziel: "Wie wird aus einem Messwert eine Zahl, und wie hält ein Regler sein Ziel?",
    groessen: [], messung: ansehen(SCHNELL),
    aufbau: [], auswertung: "Mehr Bits bedeuten feinere Stufen.",
  }];
