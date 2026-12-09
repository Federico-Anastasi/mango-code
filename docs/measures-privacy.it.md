# Privacy: l'invio delle misure

Ultimo aggiornamento: 6 dicembre 2026. Anche in [inglese](measures-privacy.md).

Questa pagina parla di una cosa sola: le velocità che Mango Code può inviare al nostro server, quando lo chiedi tu. Il resto
delle connessioni dell'app (scaricamenti, aggiornamenti, ricerca sul web, segnalazioni di problemi) è nella sezione Privacy
del [README](../README.md#privacy). I tuoi file, i tuoi messaggi e le risposte del modello non lasciano mai il tuo
computer, e non entrano mai in questo invio.

## 1. Chi è il titolare

Il titolare del trattamento è **Federico Anastasi**, che pubblica Mango Code. Per qualsiasi domanda o richiesta su questi
dati apri una segnalazione (issue) su <https://github.com/Federico-Anastasi/mango-code/issues>. Non scrivervi nulla di te che
non vuoi rendere pubblico: i dati qui sotto non ne hanno bisogno (vedi il punto 9).

## 2. A cosa serve

In Impostazioni › Computer, Mango Code può misurare quanto veloce gira un modello sul tuo computer. Se accendi «Invia le
misure in anonimo», quelle velocità vanno al nostro server, dove chiunque può cercare che velocità raggiunge una certa
combinazione di schede video, processore e memoria con un certo modello. Servono solo a questo.

## 3. Decidi tu

- **È spento finché non lo accendi.** Da spento non si prepara e non si invia nulla, nemmeno dopo una misura.
- **Prima di accendere, l'app mostra le righe che partirebbero** (Impostazioni › Computer › «Cosa inviamo»). Puoi dire di no.
- **Puoi spegnere quando vuoi.** Spegnere revoca il tuo consenso: non parte più nulla, e ciò che aspettava la rete viene
  scartato. Ciò che era già stato inviato resta sul server (punto 8).

## 4. Cosa viene inviato

Un oggetto per ogni velocità misurata. Ogni oggetto ha questi campi e nessun altro, e il server rifiuta un oggetto che ne
abbia altri:

| Campo | Cosa contiene |
|---|---|
| `schema`, `app` | la versione dell'elenco dei campi e la versione di Mango Code |
| `origin` | `measure` (una riga della misura che hai fatto) o `conversation` (le velocità di una risposta di una conversazione) |
| `date` | il giorno, come `AAAA-MM-GG`; nessuna ora |
| `system` | il nome di Windows (`Windows 11`) e il suo numero di build |
| `cpu` | il nome del processore; i suoi core prestazionali, i core efficienti e i thread; se ha AVX2, AVX-512 e VNNI |
| `ram` | la memoria in GiB, arrotondata; la banda grezza della memoria come l'ha letta la misura, se è stata letta |
| `gpus` | ogni scheda video del computer: nome, marca (`nvidia`, `amd`, `intel` o `other`), memoria in MiB, versione del driver, se è integrata |
| `model` | un modello del catalogo: la sua chiave e la quantizzazione. Un altro modello: la sua architettura, la quantizzazione se il nome è una quantizzazione, e la dimensione dei suoi file; mai il suo nome |
| `engine` | nome, versione e build del motore (`cpu`, `vulkan`, `cuda-12`...) |
| `place` | su quali schede ha girato il modello (nessuna: il processore) e i thread del processore quando ha girato lì |
| `context` | i token di contesto con cui ha girato il modello |
| `speed` | token letti e scritti al secondo, a una o più lunghezze, con quanti token, quante volte è stata ripetuta e quanto distavano le ripetizioni |

I nomi (processore, schede, sistema) sono ridotti a lettere, cifre e pochi segni, così che nessun percorso o frase possa
passare per un nome.

**Non si invia mai:** il tuo nome, il tuo account, il nome del computer o di una cartella o di un file, nessun percorso,
nessun testo di una conversazione o di un file, nessun identificativo del computer o dell'installazione, il tuo indirizzo
di rete.

Quando parte: per ogni riga della tua misura che è stata misurata e vale oggi, quando la misura finisce (e, per le righe già
presenti, quando l'app si avvia o quando accendi l'invio); e, per una conversazione, un campione la prima volta che si vede
una combinazione di schede, modello, motore e contesto, preso dalle velocità che il motore riporta per una risposta che ha
letto almeno 128 token e ne ha scritti almeno 16. Una combinazione già inviata non si invia di nuovo. Se la rete o il server
non rispondono, gli oggetti aspettano in un file nella cartella dei dati di Mango Code sul tuo computer e partono dopo.

## 5. Dove stanno i dati

Sul nostro server, in Germania, ospitato per nostro conto da Hetzner Online GmbH. Il server è un solo programma con un solo
file di database. Di ogni oggetto conserva l'oggetto così come è stato inviato, il momento in cui è arrivato (data e ora, al
secondo) e nient'altro della richiesta: né indirizzo né intestazioni.

## 6. Il tuo indirizzo di rete

Come ogni connessione, la tua arriva al server con il tuo indirizzo. Il server non lo scrive da nessuna parte. Lo usa solo
per limitare quante richieste può fare un indirizzo (oggi 30 richieste di invio all'ora e 120 ricerche al minuto): l'indirizzo
diventa un'impronta con un segreto scelto a caso all'avvio del server e tenuto solo in memoria, e si contano solo le
impronte. Dopo un riavvio i contatori non si possono collegare a quelli di prima.

## 7. Cosa può vedere chiunque

**Le righe sono pubbliche e non scadono.** Chiunque può cercarle, per schede video, processore, memoria o modello esatti, e
leggere ogni riga intera, con il momento in cui è arrivata. Nessuna riga ti nomina, ma se il tuo hardware è raro, chi sa che
ce l'hai può riconoscerlo. Invia solo se per te va bene.

## 8. Spegnere, e cosa resta

Spegnere l'invio ferma ciò che viene dopo. Non cancella ciò che è stato inviato: nelle righe non c'è nulla che dica quali
siano le tue, quindi né tu né noi possiamo distinguerle dalle altre.

## 9. Base giuridica e diritti

Le righe non dicono chi sei, quindi da sole potrebbero non essere dati personali. Le trattiamo comunque con le regole della
protezione dei dati. La base è il tuo **consenso** (art. 6.1.a del GDPR), che dai accendendo l'invio e revochi spegnendolo,
quando vuoi; la revoca non toglie validità a ciò che è stato fatto prima.

Poiché non possiamo sapere quali righe sono tue, non possiamo cercarti per darti accesso, correggerle o cancellarle. Se ci
dici l'hardware del tuo computer e, se puoi, il giorno, cerchiamo nella ricerca pubblica le righe che corrispondono e
togliamo quelle che ci dici essere tue quando siamo certi che lo siano. Puoi anche opporti al trattamento, o chiederne la
limitazione, scrivendoci come al punto 1. Puoi presentare reclamo all'autorità per la protezione dei dati del tuo paese; in
Italia è il [Garante per la protezione dei dati personali](https://www.garanteprivacy.it).

Non vendiamo i dati, non li usiamo per pubblicità e non li diamo a nessuno perché li tratti, a parte la società che li ospita.

## 10. Modifiche

Se questa pagina cambia, cambia con lei la data in alto. L'elenco dei campi del punto 4 è quello che l'app invia oggi.
