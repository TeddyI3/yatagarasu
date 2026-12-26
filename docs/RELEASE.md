# Pubblicare Yatagarasu per Linux

Usa [Release Linux](https://github.com/TeddyI3/yatagarasu/actions/workflows/release.yml) dal branch `master`. Ti serve accesso in scrittura a GitHub. La compilazione avviene sui runner GitHub. Per firmare serve l’approvazione di **TeddyI3**. Non chiedere la chiave privata e non inserire credenziali nel repository, nei log o nelle issue.

## Se la versione è già pronta

Controlla la versione in [package.json](https://github.com/TeddyI3/yatagarasu/blob/master/package.json), le [note](https://github.com/TeddyI3/yatagarasu/tree/master/packaging/release-notes) e le [release pubblicate](https://github.com/TeddyI3/yatagarasu/releases). Per esempio, se trovi `0.4.4` nel codice e `v0.4.3` su GitHub, controlla prima se devi distribuire la `0.4.4`. Se la versione su `master` è quella prevista e non esiste ancora il relativo tag, passa direttamente al punto 2. Ogni esecuzione ricompila il commit selezionato. I pacchetti presenti sul tuo PC non vengono caricati.

## 1. Preparare una nuova versione

Parti da una copia di lavoro pulita. Sostituisci `0.4.5` con il numero della nuova versione stabile, senza la lettera `v`.

```bash
git switch master
git pull --ff-only origin master
git switch -c release/0.4.5
npm version 0.4.5 --no-git-tag-version --ignore-scripts
```

1. Aggiorna anche `version` in `src-tauri/tauri.conf.json` e la sezione `[package]` in `src-tauri/Cargo.toml`.
2. Aggiorna la voce del pacchetto `yatagarasu` in `src-tauri/Cargo.lock`. Verifica che `package.json` e le due versioni del progetto in `package-lock.json` coincidano.
3. Scrivi `packaging/release-notes/0.4.5.md` in inglese. Inizia con un breve paragrafo che spieghi cosa cambia per chi usa l’app. Quel testo compare nell’avviso di aggiornamento. Lascia una riga vuota prima dell’elenco delle modifiche.
4. Con le dipendenze installate, esegui `npm test` e `npm run check` e controlla le modifiche con `git diff`.

```bash
git add package.json package-lock.json src-tauri/Cargo.toml src-tauri/Cargo.lock \
  src-tauri/tauri.conf.json packaging/release-notes/0.4.5.md
git diff --cached --check
git commit -m "Prepare Yatagarasu 0.4.5"
git push -u origin HEAD
```

Apri una pull request verso `master`, chiedi la revisione a TeddyI3 e attendi il merge. Evita di creare tag o release a mano.

## 2. Avviare la Action

Apri [Actions → Release Linux](https://github.com/TeddyI3/yatagarasu/actions/workflows/release.yml), premi **Run workflow**, seleziona **master** e scegli l’operazione.

| Operazione | Risultato | Approvazione |
| --- | --- | --- |
| `compila` | Controlla versione e note, genera AppImage, DEB e RPM senza firma. | Nessuna |
| `prova-firma` | Ricompila, firma, controlla firme e checksum e genera il manifest. Nessun tag o release. | TeddyI3 |
| `pubblica` | Esegue tutti i controlli, crea il tag e pubblica su GitHub per gli utenti. | TeddyI3 |

Per la prima prova scegli **compila**. Dopo la configurazione dei segreti da parte del titolare, esegui **prova-firma**. Per distribuire davvero la versione avvia una nuova esecuzione con **pubblica**. Il pulsante di conferma finale è **Run workflow**.

## 3. Seguire la pubblicazione

- Apri l’esecuzione e controlla il commit. Se è sbagliato, annulla subito.
- Quando compare **Waiting for review**, comunica a TeddyI3 il link dell’esecuzione, il numero di versione e l’operazione scelta. Solo lui può approvare da **Review deployments → release → Approve and deploy**. Deve essere il collaboratore ad avviare l’esecuzione perché l’autoapprovazione è disabilitata.
- Attendi la conclusione. Con `compila` il secondo job viene saltato. Gli artefatti della compilazione sono **senza firma**, disponibili per sette giorni e non vanno distribuiti.
- Con `pubblica`, verifica che [Latest](https://github.com/TeddyI3/yatagarasu/releases/latest) mostri il tag atteso, i tre pacchetti, `SHA256SUMS` e `latest.json`. Apri [il manifest degli aggiornamenti](https://github.com/TeddyI3/yatagarasu/releases/latest/download/latest.json) e verifica versione, URL e firme per i tre formati. Solo ora avvisa gli utenti.

## Se qualcosa va storto

| Sintomo | Cosa fare |
| --- | --- |
| Manca Run workflow | Controlla l’accesso in scrittura e il repository selezionato. |
| Il job viene saltato | Seleziona `master`. Con `compila` è normale che la firma venga saltata. |
| Versione o note errate | Correggi i file nella pull request e riparti dopo il merge. |
| Chiave assente, password errata o firma non valida | Fermati e invia a TeddyI3 il link del job. Non cambiare la chiave pubblica. |
| `master` è avanzato prima della pubblicazione | Rivedi le nuove modifiche e avvia una nuova esecuzione dal branch aggiornato. |
| Tag esistente o pubblicazione interrotta | Verifica tag, bozze e release insieme a TeddyI3. Non cancellare o spostare il tag. Il workflow può averlo già creato prima di un errore di caricamento. |
| App ancora alla versione precedente | Controlla che sia stata eseguita `pubblica` e verifica il manifest. L’app controlla gli aggiornamenti all’avvio e ogni sei ore. |
