## emporio: messaggi italiani. Ids are `<area>-<what>`; add new ones at the end of their area.

## core: safety, permissions, sizes, transactions and other text built in emporio-core
core-rating-safe = Sicuro
core-rating-potentially-unsafe = Potenzialmente non sicuro
core-rating-unsafe = Non sicuro
core-safety-summary-isolated = Viene eseguita in una sandbox senza accesso a file, dispositivi o altre app.
core-safety-summary-limited = Viene eseguita in una sandbox con accesso limitato.
core-safety-summary-beyond = Ha accessi che vanno oltre quelli di una normale sandbox.
core-safety-summary-escape = Può raggiungere i tuoi file o i servizi di sistema e uscire dalla sandbox.
core-mode-read-only = sola lettura
core-mode-read-write = lettura e scrittura
core-mode-create = lettura e scrittura, creata se manca
core-path-all-files = Tutti i file
core-path-host-os = Sistema operativo host
core-path-host-etc = /etc dell’host
core-path-home = Cartella home
core-path-desktop = Scrivania
core-path-documents = Documenti
core-path-downloads = Download
core-path-music = Musica
core-path-pictures = Immagini
core-path-public = Pubblici
core-path-templates = Modelli
core-path-videos = Video
core-path-config = Cartella di configurazione
core-path-data = Cartella dei dati
core-path-cache = Cartella della cache
core-finding-escape-title = Può uscire dalla sandbox
core-finding-escape-text = Può eseguire qualsiasi comando sul sistema tramite il servizio Flatpak, quindi la sandbox non ti protegge.
core-finding-bus-title = Accesso illimitato ai servizi di sistema
core-finding-bus-text = Può comunicare con ogni servizio del bus di sessione o di sistema, senza il filtraggio riservato alle app in sandbox.
core-finding-all-devices-title = Può accedere a tutti i dispositivi
core-finding-all-devices-text = Può usare ogni dispositivo del sistema, comprese webcam, microfoni e memorie di massa.
core-finding-devices-title = Può accedere ai dispositivi
core-finding-devices-text = Può usare direttamente alcuni dispositivi, come hardware USB o input grezzo.
core-finding-virtualization-title = Può usare la virtualizzazione
core-finding-virtualization-text = Può eseguire macchine virtuali con accelerazione hardware.
core-finding-x11-title = Usa il sistema di finestre legacy
core-finding-x11-text = Può vedere e controllare altre finestre e leggere la tastiera mentre è aperta.
core-finding-ssh-title = Può usare le tue chiavi SSH
core-finding-ssh-text = Può accedere ai server con le chiavi del tuo agente SSH.
core-finding-gpg-title = Può usare le tue chiavi GPG
core-finding-gpg-text = Può firmare e decifrare con le chiavi del tuo agente GPG.
core-finding-debug-title = Può usare le chiamate di sistema di debug
core-finding-debug-text = Può usare le chiamate di sistema di strumenti come perf, strace e gdb, che indeboliscono la sandbox.
core-finding-session-title = Può comunicare con i servizi di sessione
core-finding-session-text = Può comunicare con altri programmi della tua sessione.
core-finding-system-title = Può comunicare con i servizi di sistema
core-finding-system-text = Può comunicare con servizi eseguiti con privilegi di sistema.
core-finding-audio-title = Può riprodurre e registrare audio
core-finding-audio-text = Può usare altoparlanti e microfono.
core-finding-smartcards-title = Può usare le smartcard
core-finding-smartcards-text = Può comunicare con i lettori di smartcard.
core-finding-bluetooth-title = Può usare il Bluetooth
core-finding-bluetooth-text = Può comunicare con i dispositivi Bluetooth.
core-finding-canbus-title = Può usare il bus CAN
core-finding-canbus-text = Può comunicare con reti veicolari e industriali.
core-finding-network-title = Può accedere a Internet
core-finding-network-text = Può inviare e ricevere dati in rete.
core-finding-all-files-rw-title = Può leggere e modificare tutti i tuoi file
core-finding-all-files-rw-text = Ha accesso a ogni file del sistema, come te.
core-finding-all-files-ro-title = Può leggere tutti i tuoi file
core-finding-all-files-ro-text = Può leggere ogni file del sistema, ma non modificarlo.
core-finding-home-rw-title = Può leggere e modificare i tuoi file personali
core-finding-home-rw-text = Ha accesso a tutto il contenuto della cartella home.
core-finding-home-ro-title = Può leggere i tuoi file personali
core-finding-home-ro-text = Può leggere tutto il contenuto della cartella home, ma non modificarlo.
core-finding-system-files-title = Può accedere ai file di sistema
core-finding-system-files-rw-text = Può modificare i file di sistema o l’installazione di Flatpak.
core-finding-system-files-ro-text = Può leggere i file di sistema e l’installazione di Flatpak.
core-finding-folders-title = Può accedere a cartelle specifiche
core-finding-folders-text = Può leggere o modificare i file nelle cartelle elencate.
core-token-shared-network = Rete
core-token-shared-ipc = Comunicazione tra processi
core-token-sockets-x11 = Sistema di finestre X11
core-token-sockets-fallback-x11 = X11, quando Wayland non è disponibile
core-token-sockets-wayland = Sistema di finestre Wayland
core-token-sockets-inherit-wayland-socket = Wayland, dall’app genitore
core-token-sockets-pulseaudio = Audio
core-token-sockets-session-bus = Intero bus di sessione
core-token-sockets-system-bus = Intero bus di sistema
core-token-sockets-ssh-auth = Agente SSH
core-token-sockets-gpg-agent = Agente GPG
core-token-sockets-pcsc = Smartcard
core-token-sockets-cups = Stampa
core-token-sockets-pipewire = PipeWire
core-token-devices-all = Tutti i dispositivi
core-token-devices-dri = Accelerazione grafica
core-token-devices-kvm = Virtualizzazione (KVM)
core-token-devices-shm = Memoria condivisa
core-token-devices-usb = Dispositivi USB
core-token-devices-input = Dispositivi di input
core-token-features-devel = Strumenti di sviluppo (ptrace, perf)
core-token-features-multiarch = Librerie a 32 bit
core-token-features-bluetooth = Bluetooth
core-token-features-canbus = Bus CAN
core-token-features-per-app-dev-shm = Memoria condivisa privata
core-group-shared = Condivisi
core-group-sockets = Socket
core-group-devices = Dispositivi
core-group-filesystem = File system
core-group-session-bus = Bus di sessione
core-group-system-bus = Bus di sistema
core-group-features = Funzionalità
core-group-persistent = Cartelle persistenti
core-flag-shared = Condivisione
core-flag-sockets = Socket
core-flag-devices = Dispositivi
core-flag-features = Funzionalità
core-known-shared-network = Rete
core-known-shared-ipc = Comunicazione tra processi
core-known-sockets-wayland = Sistema di finestre Wayland
core-known-sockets-x11 = Sistema di finestre X11
core-known-sockets-fallback-x11 = X11 quando Wayland non è disponibile
core-known-sockets-pulseaudio = Server audio PulseAudio
core-known-sockets-session-bus = Intero bus di sessione D-Bus
core-known-sockets-system-bus = Intero bus di sistema D-Bus
core-known-sockets-ssh-auth = Agente Secure Shell
core-known-sockets-gpg-agent = Agente GPG
core-known-sockets-pcsc = Smart card
core-known-sockets-cups = Sistema di stampa
core-known-sockets-inherit-wayland-socket = Eredita il socket Wayland
core-known-devices-dri = Accelerazione GPU
core-known-devices-input = Dispositivi di input
core-known-devices-usb = Dispositivi USB
core-known-devices-kvm = Virtualizzazione
core-known-devices-shm = Memoria condivisa
core-known-devices-all = Tutti i dispositivi, fotocamere comprese
core-known-features-devel = Chiamate di sistema di sviluppo, come ptrace
core-known-features-multiarch = Programmi per altre architetture
core-known-features-bluetooth = Bluetooth
core-known-features-canbus = Bus Controller Area Network
core-known-features-per-app-dev-shm = Memoria condivisa con le altre istanze dell’app
core-bus-session = Bus di sessione
core-bus-system = Bus di sistema
core-grant-named = { $label } ({ $name })
core-grant-flag-other = { $group }: { $name }
core-grant-path-write = { $path }: accesso in scrittura
core-grant-path-read = { $path }: lettura
core-grant-path-read-write = { $path }: lettura e scrittura
core-grant-bus-session = { $name } sul bus di sessione ({ $policy })
core-grant-bus-system = { $name } sul bus di sistema ({ $policy })
core-parse-mode = la modalità dopo «:» deve essere ro, rw o create
core-parse-path-chars = un percorso non può essere vuoto né contenere «;», «:» o caratteri di controllo
core-parse-path-parent = un percorso non può contenere «..»
core-parse-path-form = usa un percorso assoluto, ~/…, home, host, host-os, host-etc o xdg-…
core-parse-bus-name = un nome di bus ha la forma org.example.Name, oppure org.example.* per un prefisso
core-parse-env-form = scrivi la variabile come NOME=valore
core-parse-env-name = il nome di una variabile ha lettere, cifre e «_», senza cifra iniziale
core-parse-env-value = un valore non può contenere caratteri di controllo
core-parse-persistent = un percorso persistente è relativo alla cartella home, senza «..» o «;»
core-portal-background-label = Esecuzione in background
core-portal-background-text = Resta in esecuzione senza finestra e si avvia all’accesso
core-portal-notifications-label = Notifiche
core-portal-notifications-text = Mostra notifiche
core-portal-camera-label = Fotocamera
core-portal-camera-text = Usa la fotocamera
core-portal-microphone-label = Microfono
core-portal-microphone-text = Registra audio
core-portal-speakers-label = Altoparlanti
core-portal-speakers-text = Riproduce audio
core-portal-location-label = Posizione
core-portal-location-text = Rileva dove ti trovi
core-portal-screenshot-label = Schermate
core-portal-screenshot-text = Cattura schermate senza chiedere
core-error-parse = errore di analisi: { $detail }
core-error-network = errore di rete: { $detail }
core-error-flatpak = flatpak: { $detail }
core-error-unauthorized = accesso a Flathub non effettuato o sessione scaduta
core-flatpak-exit-status = flatpak è terminato con stato { $code }
core-flatpak-signal = flatpak è stato terminato da un segnale
core-flatpak-not-found = il comando flatpak non è stato trovato
core-error-sysupdate = aggiornamento del sistema: { $detail }
core-sysupdate-not-authorized = non hai l’autorizzazione per modificare il sistema
core-sysupdate-exit-status = l’aggiornamento è terminato con stato { $code }
core-sysupdate-timeout = il servizio di sistema non ha risposto
core-rpmostree-updated = { $version } (aggiornata)
core-sysupdate-unavailable = questo sistema non può essere aggiornato da qui (systemd-sysupdate assente)
core-sysupdate-lost = il servizio di aggiornamento del sistema ha smesso di rispondere
core-sysupdate-busy = il servizio di aggiornamento del sistema è occupato con un altro lavoro
core-sysupdate-downloading = Download in corso…
core-sysupdate-installing = Installazione in corso…
core-sysupdate-vacuuming = Rimozione delle versioni precedenti…
core-sysupdate-feature = Applicazione della funzionalità opzionale…
core-sysupdate-vacuumed-none = Nessuna versione precedente da rimuovere.
core-sysupdate-vacuumed = { $count ->
    [one] Rimossa una versione precedente.
   *[other] Rimosse { $count } versioni precedenti.
  }
core-error-firmware = firmware: { $detail }
core-firmware-not-authorized = non hai l’autorizzazione per aggiornare il firmware
core-firmware-timeout = il servizio del firmware non ha risposto
core-firmware-unavailable = questo sistema non ha aggiornamenti del firmware (fwupd non è installato)
core-firmware-lost = il servizio del firmware ha smesso di rispondere
core-firmware-no-source = non c’è nessun file di firmware da installare
core-firmware-checksum-mismatch = il firmware scaricato non corrisponde al suo checksum e non è stato installato
core-firmware-checksum-missing = il firmware non ha un checksum con cui verificarlo e non è stato installato
core-firmware-too-large = il download del firmware è più grande del previsto ed è stato interrotto
core-firmware-refreshed = aggiornati { $count } repository di firmware
core-firmware-battery-low = la batteria è al { $level }% e questo aggiornamento richiede almeno il { $threshold }% (o il caricabatterie collegato)
core-firmware-device-battery-low = la batteria del dispositivo è al { $level }% e questo aggiornamento richiede almeno il { $threshold }%
core-firmware-downloading = Download in corso…
core-firmware-installing = Installazione in corso…
core-firmware-verifying = Verifica in corso…
core-firmware-activating = Attivazione in corso…
core-firmware-unlocking = Sblocco in corso…
core-firmware-clearing = Cancellazione del risultato…
core-firmware-remote = Modifica della sorgente del firmware…
core-firmware-refreshing = Aggiornamento delle informazioni sul firmware…
core-firmware-status-loading = Caricamento…
core-firmware-status-decompressing = Decompressione…
core-firmware-status-restarting = Riavvio del dispositivo…
core-firmware-status-writing = Scrittura del firmware…
core-firmware-status-verifying = Verifica del firmware…
core-firmware-status-scheduling = Pianificazione dell’aggiornamento…
core-firmware-status-reading = Lettura dal dispositivo…
core-firmware-status-erasing = Cancellazione…
core-firmware-status-waiting-auth = In attesa dell’autenticazione…
core-firmware-status-busy = Il dispositivo è occupato…
core-firmware-status-waiting-user = In attesa di un tuo intervento…
core-firmware-request-do-not-power-off = Non spegnere il computer né rimuovere il dispositivo durante l’aggiornamento.
core-firmware-request-replug-install = Scollega il dispositivo e ricollegalo per installare l’aggiornamento.
core-firmware-request-replug-power = Scollega il dispositivo, poi ricollegalo al caricabatterie.
core-firmware-request-remove-replug = Scollega il dispositivo e ricollegalo per continuare.
core-firmware-request-remove-usb-cable = Scollega il cavo USB dal dispositivo.
core-firmware-request-insert-usb-cable = Collega il cavo USB al dispositivo.
core-firmware-request-press-unlock = Premi il pulsante di sblocco sul dispositivo.
core-firmware-request-activate = Il dispositivo deve essere riavviato per completare l’aggiornamento.
core-firmware-problem-system-power-too-low = La batteria è troppo scarica per aggiornare.
core-firmware-problem-unreachable = Il dispositivo non è raggiungibile.
core-firmware-problem-power-too-low = La batteria del dispositivo è troppo scarica per aggiornare.
core-firmware-problem-update-pending = Un aggiornamento è già in attesa di un riavvio.
core-firmware-problem-require-ac-power = Collega il caricabatterie per aggiornare.
core-firmware-problem-lid-is-closed = Apri lo schermo per aggiornare.
core-firmware-problem-is-emulated = Il dispositivo è emulato.
core-firmware-problem-missing-license = Serve una licenza per aggiornare questo dispositivo.
core-firmware-problem-system-inhibit = Un altro programma sta impedendo gli aggiornamenti in questo momento.
core-firmware-problem-update-in-progress = Un aggiornamento è già in corso.
core-firmware-problem-in-use = Il dispositivo è in uso.
core-firmware-problem-display-required = Per aggiornare serve uno schermo collegato.
core-firmware-problem-lower-priority = Il firmware di questo dispositivo è fornito da un’altra sorgente.
core-firmware-problem-insecure-platform = Le impostazioni di sicurezza del sistema non permettono di aggiornare questo dispositivo.
core-firmware-problem-firmware-locked = Il firmware è bloccato.
core-eol-default = Non più mantenuta
core-ref-no-group = non è un flatpakref: nessun gruppo [{ $group }]
core-ref-no-name = flatpakref senza Name
core-ref-bad-name = nome applicazione “{ $name }” non valido
core-ref-bad-branch = ramo “{ $branch }” non valido
core-ref-empty = riferimento vuoto
core-ref-bad-id = id appstream non valido in “{ $arg }”
core-ref-bad-uri = URI di file “{ $arg }” non valido
core-ref-bad-scheme = schema URI “{ $scheme }” non supportato
core-ref-too-large = il file flatpakref è troppo grande
core-bundle-prefix = non è un bundle flatpak: { $why }
core-bundle-big-endian = i bundle big-endian non sono supportati
core-bundle-no-ref = nessun riferimento nei metadati
core-bundle-bad-ref = riferimento “{ $full }” inatteso
core-bundle-too-short = troppo corto
core-bundle-no-metadata = nessun dizionario di metadati
core-bundle-bad-dict = dizionario di metadati malformato
core-bundle-bad-entry = voce di metadati malformata
core-auth-paste-address = Incolla l’indirizzo completo della pagina su cui è finito il browser.
core-auth-wrong-host = Quell’indirizzo non appartiene a { $host }.
core-auth-refused = Il provider ha rifiutato l’accesso ({ $error }).
core-auth-no-code = Quell’indirizzo non contiene un codice di accesso. Incolla quello mostrato dal browser dopo aver consentito l’accesso.
core-auth-default-name = Utente Flathub
core-auth-no-provider = Flathub non ha inviato l’indirizzo del provider.
core-auth-bad-provider = Flathub ha inviato un indirizzo del provider inatteso.
core-auth-no-state = L’indirizzo del provider di Flathub non ha uno stato.
core-auth-unknown-method = Metodo di accesso “{ $method }” sconosciuto.
core-auth-start-failed = Flathub non ha potuto avviare l’accesso: { $detail }
core-auth-no-session-start = Flathub non ha avviato una sessione per l’accesso.
core-auth-other-signin = Quell’indirizzo appartiene a un altro accesso. Ricomincia e usa la pagina che si apre.
core-auth-refused-detail = Flathub ha rifiutato l’accesso: { $detail }
core-auth-expired = Quell’indirizzo è troppo vecchio o è già stato usato. Scegli di nuovo come accedere e riporta qui quello nuovo.
core-auth-email-used = Un altro account Flathub usa già l’indirizzo e-mail di questo accesso. Accedi con il provider che hai usato per quell’account.
core-auth-account-unavailable = Questo account Flathub è stato bloccato o eliminato.
core-auth-terms = Questo provider chiede prima di accettare i suoi termini di servizio. Apri il suo sito, accettali, poi accedi di nuovo.
core-auth-no-session = Flathub non ha restituito una sessione.
core-auth-not-accepted = Flathub non ha accettato la nuova sessione. Riprova.
core-http-flathub = Flathub: { $detail }
core-invalid-app-id = id applicazione “{ $app_id }” non valido
## end core

## shell: sidebar, top bar, tab bar, banners, shortcuts, notifications, CLI
shell-nav-explore = Esplora
shell-nav-curated = Selezionate
shell-nav-bookmarks = Preferiti
shell-nav-installed = Installate
shell-nav-updates = Aggiornamenti
shell-nav-activity = Attività
shell-nav-permissions = Permessi
shell-nav-repositories = Repository
shell-nav-account = Account
shell-nav-group-discover = Scopri
shell-nav-group-computer = Questo computer
shell-nav-group-manage = Gestisci
shell-more = Altro
shell-search-placeholder = Cerca app, sviluppatori e categorie
shell-back = Indietro
shell-install-file = Installa da file
shell-refresh = Aggiorna
shell-refresh-failed = Impossibile aggiornare il catalogo delle app: { $error }
shell-flatpak-check = Riprova
shell-dismiss = Chiudi
shell-flatpak-missing = Flatpak non è installato.
shell-flatpak-missing-body = Puoi sfogliare il catalogo, ma installazione e aggiornamenti restano disattivati finché non lo installi.
shell-no-flatpak = flatpak non trovato
shell-tag-get = Ottieni
shell-tag-install = Installa
shell-tag-open = Apri
shell-tag-update = Aggiorna
shell-tag-updating = Aggiorno { $percent }%
shell-tag-installing = Installo { $percent }%
shell-tag-removing = Rimozione…
shell-tag-queued = In coda
shell-tag-queued-position = In coda · { $position }º
shell-tag-retry = Riprova
shell-background-reason = Continua a cercare aggiornamenti e porta a termine quelli in corso
shell-see-all = Mostra tutto
shell-decimal-separator = ,
shell-file-chooser-failed = Impossibile aprire il selettore di file: { $error }
shell-drop-file = Rilascia un file .flatpakref, .flatpak o un .cab di firmware per installarlo, o un .flatpakrepo per aggiungere un repository.
shell-loading-image = Caricamento immagine…
shell-installation-not-found = installazione non trovata
shell-job-installing = Installazione di { $name }
shell-job-updating = Aggiornamento di { $name }
shell-job-updating-all = Aggiornamento di tutte le applicazioni
shell-origin-file = Installata da un file. Non riceverà aggiornamenti.
shell-origin-disabled = Il suo repository “{ $remote }” è disattivato. Non riceverà aggiornamenti.
shell-notify-title = Aggiornamenti disponibili
shell-notify-all-new = { $count ->
    [one] È disponibile l’aggiornamento di un’applicazione.
   *[other] Sono disponibili aggiornamenti per { $count } applicazioni.
  }
shell-notify-some-new = { $new ->
    [one] Un aggiornamento è nuovo, { $total } in totale disponibili.
   *[other] { $new } aggiornamenti sono nuovi, { $total } in totale disponibili.
  }
shell-cli-search-needs-query = --search richiede una ricerca
shell-cli-unknown-option = opzione sconosciuta { $option }
shell-cli-error = emporio: { $message }
    Prova “emporio --help”.
shell-cli-forward-failed = emporio: impossibile contattare l’istanza in esecuzione: { $error }
shell-cli-usage =
    Uso: emporio [OPZIONE...] [PERCORSO|URI...]

    Un negozio di app Flatpak.

    Argomenti:
      PERCORSO|URI    un file .flatpakref o .flatpak, un URL .flatpakref (https://, flatpak+https://),
                      oppure appstream:ID

    Opzioni:
      --no-window     esegui in background senza aprire una finestra
      --search RICERCA  apri la finestra sui risultati di RICERCA
      -h, --help      mostra questo aiuto
      --version       mostra la versione

    Un’istanza già in esecuzione riceve gli argomenti e il nuovo processo termina.
shell-forward = Avanti
shell-home = Pagina iniziale
shell-keys-title = Scorciatoie da tastiera
shell-keys-close = Chiudi
shell-keys-group-navigation = Spostarsi
shell-keys-group-search = Ricerca
shell-keys-group-lists = Installate e Aggiornamenti
shell-keys-group-app = Pagina dell’app
shell-keys-group-general = Generali
shell-keys-back = Torna indietro
shell-keys-forward = Vai avanti
shell-keys-home = Vai alla prima pagina
shell-keys-prev-page = Pagina precedente della barra laterale
shell-keys-next-page = Pagina successiva della barra laterale
shell-keys-jump = Apri una delle prime nove pagine
shell-keys-focus = Passa da un controllo all’altro
shell-keys-activate = Premi il controllo selezionato
shell-keys-close-dialog = Chiudi una finestra di dialogo o un menu
shell-keys-search = Cerca
shell-keys-search-open = Apri il risultato migliore
shell-keys-list-move = Seleziona l’app sopra o sotto
shell-keys-list-jump = Salta una pagina, o vai alla prima o all’ultima app
shell-keys-list-open = Apri l’app selezionata
shell-keys-list-tag = Usa il pulsante dell’app selezionata
shell-keys-shots = Schermata precedente o successiva
shell-keys-install-file = Installa da file
shell-keys-refresh = Aggiorna
shell-keys-settings = Impostazioni
shell-keys-text-bigger = Testo più grande
shell-keys-text-smaller = Testo più piccolo
shell-keys-text-reset = Dimensione del testo del sistema
shell-keys-shortcuts = Scorciatoie da tastiera
shell-keys-close-window = Chiudi la finestra
shell-keys-quit = Esci
## end shell

## explore: Explore, categories, collections, search
explore-category-audio-video = Audio e video
explore-category-audio = Audio
explore-category-video = Video
explore-category-development = Sviluppo
explore-category-education = Istruzione
explore-category-game = Giochi
explore-category-graphics = Grafica
explore-category-network = Internet
explore-category-office = Ufficio
explore-category-science = Scienza
explore-category-settings = Impostazioni
explore-category-system = Sistema
explore-category-utility = Utilità
explore-top-charts = Classifiche
explore-trending-now = In tendenza
explore-new-updated = Novità e aggiornamenti
explore-apps = App
explore-thousands-sep = .
explore-decimal-sep = ,
explore-apps-count = { $count ->
    [one] { $shown } app
   *[other] { $shown } app
}
explore-apps-count-more = { $shown }+ app
explore-categories-count = { $count ->
    [one] { $count } categoria
   *[other] { $count } categorie
}
explore-month-short = { $month ->
    [1] gen
    [2] feb
    [3] mar
    [4] apr
    [5] mag
    [6] giu
    [7] lug
    [8] ago
    [9] set
    [10] ott
    [11] nov
   *[12] dic
}
explore-month-long = { $month ->
    [1] gennaio
    [2] febbraio
    [3] marzo
    [4] aprile
    [5] maggio
    [6] giugno
    [7] luglio
    [8] agosto
    [9] settembre
    [10] ottobre
    [11] novembre
   *[12] dicembre
}
explore-date-short = { $day } { $month }
explore-date-short-year = { $day } { $month } { $year }
explore-date-long = { $day } { $month }
explore-flathub-missing = Il remote “flathub” non è configurato su questo computer
explore-tip-install = Installa { $name }
explore-tip-open = Apri { $name }
explore-tip-update = Aggiorna { $name }
explore-tip-retry = Riprova con { $name }
explore-tip-progress = Mostra l’avanzamento in Attività
explore-retry = Riprova
explore-offline-title = Impossibile raggiungere Flathub.
explore-offline-body = Vengono mostrate le app presenti su questo computer.
explore-latest-release = Ultima versione
explore-app-of-day-dated = App del giorno · { $day }
explore-app-of-day = App del giorno
explore-app-of-week = App della settimana
explore-scroll-left = Scorri a sinistra
explore-scroll-right = Scorri a destra
explore-installs-month = { $count } installazioni al mese
explore-fewer-categories = Meno categorie
explore-all-categories = Tutte le categorie
explore-browse-by-category = Esplora per categoria
explore-category-empty-title = Nessuna app in questa categoria
explore-category-empty-body = Il catalogo non elenca ancora nulla qui. Aggiornalo oppure sfoglia le altre categorie.
explore-browse-categories = Esplora le categorie
explore-collection-offline-title = Impossibile raggiungere Flathub
explore-collection-offline-body = Questo elenco proviene da Flathub. Controlla la connessione e riprova.
explore-collection-empty-title = Niente da mostrare al momento
explore-collection-empty-body = Flathub non ha restituito alcuna app per questo elenco.
explore-back-to-explore = Torna a Esplora
explore-results-for = Risultati per “{ $query }”
explore-no-match-title = Nessuna app corrisponde a “{ $query }”
explore-no-match-body = Controlla l’ortografia oppure sfoglia le categorie.
explore-best-match = Migliore corrispondenza
## end explore

## preinstall: apps the distributor recommends (Installed page)
preinstall-title = Consigliate dal sistema: { $count } { $count ->
    [one] app
   *[other] app
}
preinstall-and-more = { $count ->
    [one] { $names } e un’altra
   *[other] { $names } e altre { $count }
}
preinstall-install-all = Installa tutte
preinstall-queued = In coda
preinstall-installing = Installazione in corso…
preinstall-progress = Installazione… { $percent }%
preinstall-job = Installazione delle app consigliate dal sistema
## end preinstall

## page: app page, safety card, add-ons, details, file install confirmation
page-url-homepage = Sito web
page-url-bug-tracker = Segnala un problema
page-url-donation = Dona
page-url-help = Aiuto
page-url-translate = Traduci
page-url-source = Codice sorgente
page-url-contact = Contatti
page-url-other = Maggiori informazioni
page-scope-user = Utente
page-scope-system = Sistema
page-month = { $month ->
    [1] gen
    [2] feb
    [3] mar
    [4] apr
    [5] mag
    [6] giu
    [7] lug
    [8] ago
    [9] set
    [10] ott
    [11] nov
   *[12] dic
}
page-date = { $day } { $month } { $year }
page-license-proprietary = Proprietaria
page-license-and = e { $rest }
page-retry = Riprova
page-open-repositories = Apri i repository
page-load-failed = Impossibile caricare { $id }.
page-unavailable-title = Questa app non è disponibile al momento
page-unavailable-body = Controlla la connessione e i repository, poi riprova.
page-eol = Questa app non è più mantenuta.
page-file-banner-title = Da un file su questo computer.
page-file-exported = Esportata da { $origin }. Controlla a cosa può accedere, poi installala.
page-file-check = Controlla a cosa può accedere, poi installala.
page-file-url = Si installa da { $url }. Controlla prima a cosa può accedere.
page-reinstall-title = Reinstallazione di { $name }
page-reinstall-button = Ricevi aggiornamenti da { $title }
page-verified = Verificata da Flathub
page-install-line = { $scope ->
    [system] Installazione di sistema
   *[user] Installazione utente
 } · da { $source }
sources-count = { $count ->
    [one] { $count } fonte
   *[other] { $count } fonti
}
page-sources-tip = Scegli quale remote, ramo o installazione usare
page-source-installed = Installata
page-source-installed-from = Installata da { $remote }
page-also-installed = Installata anche: { $copies }
page-source-file-short = un file
page-source-file = Un file su questo computer
page-waiting = In attesa di altre attività
page-job-installing = Installazione di { $name }
page-job-updating = Aggiornamento di { $name }
page-job-removing = Rimozione di { $name }
page-tip-install-file = Installa { $name } dal file
page-tip-install-from = Installa { $name } da { $source }
page-tip-install-from-size = Installa { $name } da { $source }, { $size }
page-tip-update = Aggiorna { $name }
page-tip-open = Apri { $name }
page-tip-retry = Riprova: { $name }
page-remote-missing = Il repository “{ $remote }” non è configurato
page-open = Apri
page-cancel = Annulla
page-more = Altro
page-menu-permissions = Permessi
page-menu-copied = Copiato
page-menu-copy-command = Copia comando di installazione
page-menu-copy-id = Copia ID app
page-menu-flathub = Apri su flathub.org
page-menu-uninstall = Rimuovi…
page-uninstall-title = Rimuovere { $name }?
page-uninstall-body = Viene rimossa da questo computer. Le sue impostazioni e i suoi dati restano in ~/.var/app/{ $id }.
page-uninstall-body-data = Viene rimossa da questo computer, insieme alle sue impostazioni e ai suoi dati in ~/.var/app/{ $id }.
page-uninstall-body-no-data = Viene rimossa da questo computer.
page-uninstall-delete-data = Elimina anche impostazioni e dati
page-uninstall-confirm = Rimuovi
page-strip-safety = Sicurezza
page-strip-no-access = Nessun accesso oltre la sandbox
page-strip-size-on-disk = Spazio su disco
page-strip-download-size = Dimensione download
page-strip-on-disk = { $size } su disco
page-strip-license = Licenza
page-strip-updated = Aggiornata
page-strip-version = Versione
page-strip-version-sub = versione { $version }
page-strip-downloads = Download
page-strip-all-time = in totale
page-strip-age = Età consigliata
page-strip-flags = { $count ->
    [0] nessun contenuto segnalato
    [one] { $count } contenuto segnalato
   *[other] { $count } contenuti segnalati
}
page-shot-prev = Schermata precedente
page-shot-next = Schermata successiva
page-shot-open = Mostra a grandezza piena
page-shot-close = Chiudi
page-about = Informazioni
page-show-more = Mostra altro
page-show-less = Mostra meno
page-whats-new = Novità
page-latest-only = Solo l’ultima
page-all-versions = Tutte le versioni
page-details = Dettagli
page-detail-developer = Sviluppatore
page-detail-version = Versione
page-detail-license = Licenza
page-detail-source = Origine
page-detail-installation = Installazione
page-detail-runtime = Runtime
page-detail-ref = Ref
page-detail-app-id = ID app
page-safety = Sicurezza
page-safety-not-installed = I permessi sono elencati dopo l’installazione dell’app.
page-safety-load-failed = Impossibile caricare i permessi: { $error }
page-safety-edit = Modifica permessi
page-safety-hide-details = Nascondi dettagli
page-safety-show-details = Dettagli
page-safety-all = Tutti i permessi
page-safety-overridden = Include le modifiche degli override di Flatpak.
page-safety-none = Nessun accesso concesso oltre la sandbox.
page-addons = Componenti aggiuntivi
page-addons-installed = Installato
page-addons-remove = Rimuovi
page-addons-install = Installa { $name }
page-addons-show-fewer = Mostra meno
page-addons-show-all = { $count ->
    [one] Mostra { $count } componente aggiuntivo
   *[other] Mostra tutti i { $count } componenti aggiuntivi
}
## end page

## mime: default app for file types and links, on the app page
mime-title = App predefinita per
mime-browser = Browser web
mime-email = Email
mime-pdf = Documenti PDF
mime-documents = Documenti
mime-images = Immagini
mime-video = Video
mime-audio = Audio
mime-text = File di testo
mime-archives = Archivi
mime-other = Altri tipi di file
mime-make-default = Rendi predefinita
mime-is-default = Predefinita
mime-saving = Salvataggio…
mime-status-default = { $count ->
    [one] Predefinita per questo tipo
   *[other] Predefinita per tutti i { $count } tipi
}
mime-status-partial = { $set ->
    [one] Predefinita per { $set } tipo su { $count }
   *[other] Predefinita per { $set } tipi su { $count }
}
mime-status-partial-others = { $set ->
    [one] Predefinita per { $set } tipo su { $count }; gli altri si aprono con { $apps }
   *[other] Predefinita per { $set } tipi su { $count }; gli altri si aprono con { $apps }
}
mime-status-others = Si apre con { $apps }
mime-status-none = Nessuna app predefinita
mime-error = Impossibile cambiare l’app predefinita: { $detail }
## end mime

## lists: Installed, Updates, Activity
lists-scope-user = Utente
lists-scope-system = Sistema
lists-from-file = Da file
lists-today = Oggi
lists-yesterday = Ieri
lists-verb-updated = Aggiornato
lists-verb-updating = Aggiornamento
lists-verb-removed = Rimosso
lists-verb-removing = Rimozione
lists-verb-added = Aggiunto
lists-verb-adding = Aggiunta
lists-verb-changed = Modificato
lists-verb-changing = Modifica
lists-verb-installed = Installato
lists-verb-installing = Installazione
lists-err-disk = Spazio su disco insufficiente.
lists-err-auth = Autorizzazione annullata. Le installazioni di sistema richiedono la password.
lists-err-network = Impossibile raggiungere la rete.
lists-err-checksum = Il download non corrisponde al checksum.
lists-err-repo = Impossibile raggiungere il repository.
lists-installed = Installate
lists-apps-count = { $count } { $count ->
    [one] app
   *[other] app
}
lists-runtimes-count = { $count } { $count ->
    [one] runtime
   *[other] runtime
}
lists-apps-count-of = { $shown } su { $count } { $count ->
    [one] app
   *[other] app
}
lists-runtimes-count-of = { $shown } su { $count } { $count ->
    [one] runtime
   *[other] runtime
}
lists-on-disk = { $size } su disco
lists-filter-apps = Filtra le app installate
lists-filter-runtimes = Filtra i runtime installati
lists-tab-apps = App
lists-tab-runtimes = Runtime
lists-empty-runtimes-title = Nessun runtime installato
lists-empty-runtimes-hint = I runtime arrivano con le app che ne hanno bisogno.
lists-empty-apps-title = Ancora nulla di installato
lists-empty-apps-hint = Le app che installi da Esplora compaiono qui.
lists-browse = Esplora app
lists-clear-filter = Cancella filtro
lists-no-match-apps = Nessuna app corrisponde a “{ $query }”
lists-no-match-runtimes = Nessun runtime corrisponde a “{ $query }”
lists-col-name = Nome
lists-col-version = Versione
lists-col-size = Dimensione
lists-col-source = Origine
lists-col-update-size = Dimensione
lists-runtime-sub = Runtime · { $arch }
lists-updating-title = Aggiornamento di { $name }
lists-removing-title = Rimozione di { $name }
lists-more = Altro
lists-menu-open = Apri
lists-menu-details = Dettagli
lists-menu-permissions = Permessi
lists-menu-copy-id = Copia ID app
lists-menu-remove = Rimuovi
lists-updates = Aggiornamenti
lists-checking = Controllo…
lists-check-now = Controlla ora
lists-already-checking = Controllo già in corso
lists-update-all = Aggiorna tutto
lists-updates-count = { $count } { $count ->
    [one] aggiornamento
   *[other] aggiornamenti
}
lists-check-failed = Impossibile cercare aggiornamenti.
lists-cannot-check = Impossibile cercare aggiornamenti
lists-unknown-title = Aggiornamenti sconosciuti
lists-unknown-hint = Le tue app non sono cambiate. Riprova tra un momento.
lists-last-checked-today = Ultimo controllo alle { $time }.
lists-last-checked-yesterday = Ultimo controllo ieri alle { $time }.
lists-last-checked-date = Ultimo controllo il { $day } alle { $time }.
lists-file-no-updates-hint = Le app installate da file non ricevono aggiornamenti.
lists-up-to-date = Tutto aggiornato
lists-file-no-updates = Non ci sono aggiornamenti per le app installate da file.
lists-hide-notes = Nascondi le note di rilascio
lists-show-notes = Mostra le note di rilascio
lists-whats-new = Novità in { $version }
lists-waiting = In attesa dell’operazione corrente · { $scope }
lists-running-count = { $count } in corso
lists-queued-count = { $count } in coda
lists-activity = Attività
lists-activity-empty-title = Ancora nessuna attività
lists-activity-empty-hint = Installazioni, aggiornamenti e rimozioni compaiono qui, con i loro risultati.
lists-cancel = Annulla
lists-running = In corso
lists-history = Cronologia
lists-clear-history = Cancella cronologia
lists-failed = Non riuscito
lists-cancelled = Annullato
lists-cancelled-detail = Annullato prima del termine.
## end lists

## sysapps: apps that ship with the operating system
sysapps-title = Incluse nel sistema
sysapps-source = Sistema operativo
sysapps-updated-with-os = Aggiornata con il sistema operativo
sysapps-launch-failed = Impossibile avviare { $name }.
## end sysapps

## system: Permissions, Repositories, Account, Bookmarks, Curated
system-try-again = Riprova
system-perms-not-installed = L’app non è installata.
system-perms-no-user-install = Impossibile trovare l’installazione utente: HOME non è impostata.
system-perms-no-home = HOME non è impostata
system-perms-save-failed = Impossibile salvare i permessi: { $error }
system-perms-portal-save-failed = Impossibile salvare il permesso del portale: { $error }
system-perms-restrict-failed = Impossibile limitare i nuovi permessi: { $error }
system-perms-updating = Aggiornamento di { $name }
system-perms-mode-off = No
system-perms-mode-read-only = Lettura
system-perms-mode-read-write = Lettura e scrittura
system-perms-mode-create = Crea
system-perms-bus-none = Nessuno
system-perms-bus-see = Vedi
system-perms-bus-talk = Parla
system-perms-bus-own = Possiedi
system-perms-changed = Modificato
system-perms-add = Aggiungi
system-perms-title-all = Permessi di tutte le app
system-perms-title-app = Permessi di { $name }
system-perms-reset = Ripristina predefiniti
system-perms-nothing-changed = Nessuna modifica
system-perms-network = Rete
system-perms-sockets = Socket
system-perms-read-failed = Impossibile leggere i permessi.
system-perms-intro-global = Le modifiche qui valgono per tutte le app, sotto quelle di ogni singola app. Hanno effetto al prossimo avvio di un’app.
system-perms-intro-app = Le modifiche sono salvate come tue impostazioni e hanno effetto al prossimo avvio dell’app. “Ripristina predefiniti” torna a ciò che l’app richiede.
system-perms-per-app = Permessi per app
system-perms-per-app-hint = Scegli un’app per cambiare ciò che solo quell’app può fare.
system-perms-no-apps = Nessuna app installata.
system-perms-no-apps-hint = Installa un’app e i suoi permessi appariranno qui.
system-perms-filesystem = File system
system-perms-filesystem-hint = Cartelle fuori dalla sandbox. “Crea” crea anche la cartella se manca.
system-perms-set-by-app = Impostato dall’app
system-perms-remove = Rimuovi
system-perms-persistent = Cartelle persistenti
system-perms-persistent-hint = Cartelle della home della sandbox conservate nei dati dell’app.
system-perms-restore = Ripristina
system-perms-unset = Annulla
system-perms-env-unset = non impostata
system-perms-environment = Ambiente
system-perms-bus-hint = Nomi D-Bus che l’app può vedere, contattare o possedere. I nuovi nomi sono aggiunti con Parla.
system-perms-portals = Portali
system-perms-portals-unavailable = L’archivio dei permessi non è disponibile.
system-perms-portals-hint = Risposte alle richieste che le app fanno tramite il desktop. “Chiedi” permette all’app di chiedere di nuovo.
system-perms-portal-ask = Chiedi
system-perms-portal-allow = Consenti
system-perms-portal-deny = Nega
system-perms-update-restricted = Aggiorna, mantieni limitata
system-perms-update-new-grants = Questo aggiornamento richiede nuovi permessi.
system-remotes-user-installation = Installazione utente
system-remotes-system-installation = Installazione di sistema
system-remotes-add-flathub = Aggiungi Flathub
system-remotes-adding-flathub = Aggiunta di Flathub
system-remotes-title = Repository
system-remotes-intro = Le app provengono da questi repository. Un repository disattivato resta configurato, ma le sue app sono nascoste e non vengono aggiornate.
system-remotes-working = In corso…
system-remotes-switching-off = Disattivazione di { $name }
system-remotes-switching-on = Attivazione di { $name }
system-remotes-remove = Rimuovi
system-remotes-uninstall-and-remove = { $count ->
    [one] Disinstalla { $count } e rimuovi
   *[other] Disinstalla { $count } e rimuovi
}
system-remotes-removing = Rimozione del repository { $name }
system-remotes-cancel = Annulla
system-remotes-badge-user = Utente
system-remotes-badge-system = Sistema
system-remotes-installed-count = { $count ->
    [one] { $count } installata
   *[other] { $count } installate
}
system-remotes-off = Disattivato
system-remotes-for-me = Per me
system-remotes-for-everyone = Per tutti
system-remotes-name-invalid = Dai un nome al repository: lettere, cifre, '-', '_' e '.'
system-remotes-name-taken = In questa installazione c'è già un repository chiamato { $name }. Scegli un altro nome.
system-remotes-adding = Aggiunta del repository { $name }
system-remotes-add = Aggiungi
system-remotes-address = Indirizzo
system-remotes-address-placeholder = https://example.org/repo.flatpakrepo, o un percorso di file
system-remotes-name = Nome (facoltativo, ricavato dal nome del file)
system-remotes-add-title = Aggiungi un repository
system-remotes-add-hint = Da un indirizzo o file .flatpakrepo. “Per tutti” richiede la tua password.
system-remotes-none-user = Nessun repository configurato per te. Aggiungine uno qui sotto.
system-remotes-none-system = Nessun repository configurato per tutti gli utenti di questo computer.
system-account-expired = La sessione di Flathub è scaduta. Accedi di nuovo per usare i tuoi segnalibri.
system-account-sign-out-failed = Disconnesso qui, ma non è stato possibile avvisare Flathub: { $error }
system-account-bookmark-failed = Impossibile modificare il segnalibro: { $error }
system-account-signed-in = Connesso a Flathub
system-account-signed-in-as = Connesso a Flathub · @{ $login }
system-account-sign-in = Accedi a Flathub
system-account-title = Account Flathub
system-account-bookmarked-count = { $count ->
    [one] 1 app nei segnalibri
   *[other] { $count } app nei segnalibri
}
system-account-bookmarks-loading = Caricamento dei segnalibri…
system-account-bookmarks-failed = Impossibile caricare i segnalibri: { $error }
system-account-sign-out = Esci
system-account-open-bookmarks = Apri segnalibri
system-account-bookmarks = Segnalibri
system-account-bookmarks-hint = Sono i preferiti del tuo account flathub.org, tenuti sincronizzati. La sessione è salvata nel portachiavi di sistema (o in un file privato se non c’è); Flathub la chiude 24 ore dopo l’accesso.
system-account-your-bookmarks = I tuoi segnalibri
system-account-sign-in-hint = Aggiungi le app ai segnalibri e tienile sincronizzate con flathub.org.
system-account-sign-in-with = Accedi con
system-account-sign-in-how = Il browser finisce su una pagina di Flathub che dice “Login failed”. È normale: Flathub completa solo gli accessi iniziati sul suo sito. Copia l’indirizzo di quella pagina e torna qui per terminare.
system-account-unreachable = Impossibile raggiungere Flathub.
system-account-providers-unavailable = I metodi di accesso non sono disponibili al momento.
system-account-providers-unavailable-hint = Controlla la connessione, poi riprova.
system-account-no-providers = Flathub non offre metodi di accesso al momento.
system-account-no-providers-hint = Riprova più tardi.
system-account-continue = Continua
system-account-opens-browser = Apre il browser
system-account-contacting = Contatto Flathub per { $name }…
system-account-signing-in = Accesso in corso…
system-account-open-browser = Apri il browser
system-account-sign-in-failed = Accesso non riuscito.
system-account-step-1 = Il browser ha aperto { $name }. Accedi lì e consenti l’accesso a Flathub.
system-account-step-2 = Il browser arriva poi a una pagina di flathub.org che dice “Login failed”. È normale: non riprovare lì, copia l’indirizzo della pagina dalla barra degli indirizzi.
system-account-step-3 = Torna a questa finestra: l’accesso si completa da solo. Se non succede, incolla qui l’indirizzo.
system-account-finish = Termina accesso
system-account-open-browser-again = Riapri il browser
system-account-cancel = Annulla
system-account-finish-title = Termina l’accesso con { $name }
system-account-bookmarks-load-failed = Impossibile caricare i segnalibri.
system-account-apps-count = { $count ->
    [one] 1 app
   *[other] { $count } app
}
system-account-refresh = Aggiorna segnalibri
system-account-no-bookmarks = Ancora nessun segnalibro.
system-account-no-bookmarks-hint = Aggiungi un’app ai segnalibri dalla sua pagina e la troverai qui.
system-account-unavailable = Non disponibile su Flathub
system-account-remove-bookmark = Rimuovi segnalibro
system-account-bookmarked = Nei segnalibri
system-account-bookmark = Segnalibro
system-account-bookmark-remove-tip = Rimuovi dai segnalibri di Flathub
system-account-bookmark-add-tip = Aggiungi ai segnalibri di Flathub
system-account-waiting = In attesa di Flathub
system-curated-empty = Ancora nulla in evidenza.
system-curated-empty-hint = Il tuo distributore non ha aggiunto sezioni a questa pagina.
system-curated-read-failed = Impossibile leggere { $path }.
system-curated-title = In evidenza
system-curated-installing = Installazione di { $name }
system-curated-updating = Aggiornamento di { $name }
system-curated-install-all = Installa tutte
system-curated-show-more = { $count ->
    [one] Mostrane ancora { $count }
   *[other] Mostrane ancora { $count }
}
system-curated-article-failed = Impossibile caricare questo articolo.
## end system

## autostart: avvio all'accesso
autostart-title = Avvia all'accesso
autostart-hint = Avvia l'app quando accedi al desktop
autostart-failed = Impossibile cambiare l'avvio all'accesso di { $name }: { $error }
## end autostart

## os: aggiornamenti del sistema operativo
os-name-fallback = Sistema operativo
os-class-sysext = Estensione di sistema
os-class-confext = Estensione di configurazione
os-class-portable = Servizio portatile
os-class-machine = Macchina virtuale
os-class-component = Componente
os-badge-running = In uso
os-badge-installed = Installata
os-badge-downloaded = Scaricata
os-badge-available = Disponibile
os-badge-protected = Protetta
os-badge-obsolete = Obsoleta
os-badge-incomplete = Incompleta
os-badge-interrupted = Interrotta
os-tag-restart = Riavvio necessario
os-tag-repair = Da riparare
os-tag-retry = Riprova il download
os-running = In uso { $version }
os-installed = Installata { $version }
os-versions = Versioni
os-versions-empty = Nessuna versione trovata.
os-release-notes = Note di rilascio
os-updates-sub = Sistema operativo
os-components = Componenti
os-component-none = Nessun componente separato.
os-features = Funzioni opzionali
os-features-pending = Le modifiche si applicano con il prossimo aggiornamento.
os-features-apply = Applica le modifiche
os-feature-suggested = Consigliata
os-feature-docs = Documentazione
os-menu-home = Sito web
os-menu-support = Ottieni assistenza
os-menu-report = Segnala un problema
os-menu-vacuum = Rimuovi le versioni vecchie
os-menu-copy-version = Copia la versione
os-menu-repair = Ripara
os-menu-install-version = Installa questa versione
os-error-title = Impossibile leggere lo stato del sistema
os-error-retry = Riprova
os-offline-title = Il servizio di sistema non è disponibile
os-offline-body = Da qui non si possono controllare gli aggiornamenti del sistema operativo.
os-empty-title = Niente da aggiornare
os-empty-hint = Questo sistema non offre aggiornamenti da qui.
os-restart-lead = { $name } { $version } è installato.
os-restart-body = Riavvia per usare la nuova versione.
os-restart-later = Più tardi
os-restart-now = Riavvia ora
os-restart-confirm-title = Riavviare il computer?
os-restart-confirm-body = Prima salva il tuo lavoro. Il computer si riavvia subito.
os-shutdown-body = Un aggiornamento del firmware richiede lo spegnimento: spegni il computer, poi riaccendilo.
os-shutdown-now = Spegni ora
os-shutdown-confirm-title = Spegnere il computer?
os-shutdown-confirm-body = Prima salva il tuo lavoro. Il computer si spegne subito; riaccendilo per completare l’aggiornamento.
power-busy = Per riavviare o spegnere attendi che l’installazione di firmware e aggiornamenti di sistema sia terminata.
os-strip-running = In uso
os-strip-installed = Installata
os-strip-installed-restart = Installata, riavvia per usarla
os-strip-downloaded = Scaricata
os-strip-interrupted = Download interrotto
os-strip-up-to-date = Aggiornato
os-strip-unchecked = Non controllato
os-strip-unchecked-sub = Serve un amministratore
os-strip-offline = Non disponibile
os-strip-available = Disponibile
os-strip-checks = Controllo aggiornamenti
os-strip-off = Disattivato
os-strip-last = Controllato { $when }
os-strip-next = Alle { $time } · ultimo { $last }
os-strip-next-only = Alle { $time }
os-day-today = Oggi
os-day-tomorrow = Domani
os-day-yesterday = Ieri
os-strip-versions = Versioni
os-strip-protected = { $count ->
    [one] Una protetta
   *[other] { $count } protette
  }
os-when-today = oggi alle { $time }
os-when-tomorrow = domani alle { $time }
os-when-yesterday = ieri alle { $time }
os-when-date = { $day } alle { $time }
os-job-updating = Aggiornamento di { $name } a { $version }
os-job-installing = Installazione di { $name } { $version }
os-job-repairing = Riparazione di { $name } { $version }
os-job-retrying = Nuovo download di { $name } { $version }
os-job-adopted-download = Download di un aggiornamento di sistema avviato altrove
os-job-adopted-install = Installazione di un aggiornamento di sistema avviata altrove
os-job-adopted-vacuum = Liberazione di spazio per gli aggiornamenti di sistema, avviata altrove
os-job-apply = Applicazione delle modifiche a { $name }
os-job-vacuum = Rimozione delle versioni vecchie di { $name }
os-job-feature-on = Attivazione di { $feature }
os-job-feature-off = Disattivazione di { $feature }
os-job-component-updating = Aggiornamento di { $name } a { $version }
os-notify-available = { $name } { $version } è disponibile
os-notify-available-body = Apri emporio per aggiornare.
os-notify-restart = { $name } è pronto
os-notify-restart-body = Riavvia per usare la nuova versione.
os-status-apps = { $count ->
    [one] Un aggiornamento di app
   *[other] { $count } aggiornamenti di app
  }
os-status-available = { $name } { $version } è disponibile
os-status-interrupted = { $name } { $version }: download interrotto
os-status-restart = { $name } { $version }: riavvio necessario
os-status-none = Tutto è aggiornato.
## end os

## ext: estensioni di sistema e di configurazione
ext-title = Estensioni
ext-refresh = Aggiorna
ext-refreshing = Aggiornamento…
ext-busy-tip = Un'altra modifica è in corso.
ext-empty = Nessuna estensione installata. Le immagini delle estensioni di sistema vanno in /var/lib/extensions, quelle delle estensioni di configurazione in /var/lib/confexts.
ext-version = Versione { $version }
ext-source-sysupdate = Aggiornata con il sistema
ext-source-manual = Aggiunta a mano
ext-source-system = Parte del sistema
ext-merged = Attiva
ext-not-merged = Non attiva
ext-disabled = Disattivata
ext-error-title = Impossibile gestire le estensioni.
ext-error-tool = { $tool } non è riuscito: { $detail }
ext-error-denied = Non hai il permesso di modificare le estensioni.
ext-error-exists = Impossibile spostare { $name }: esiste già un file con questo nome.
ext-error-failed = La modifica non è riuscita: { $detail }
ext-error-exit = La modifica non è riuscita (codice di uscita { $code }).
ext-error-missing = { $tool } non è installato su questo sistema.
## end ext

## firmware
fw-job-install = Aggiornamento di { $name } alla { $version }
fw-job-store-checksums = Salvataggio dei checksum di { $name }
fw-job-verify = Verifica di { $name }
fw-job-activate = Attivazione di { $name }
fw-job-unlock = Sblocco di { $name }
fw-job-clear = Cancellazione dell'ultimo risultato di { $name }
fw-job-remote-on = Attivazione di { $name }
fw-job-remote-off = Disattivazione di { $name }
fw-job-refresh = Controllo degli aggiornamenti del firmware
fw-file-no-devices = Nessun dispositivo di questo computer può usare questo file.
fw-notify-available = { $count ->
    [one] È disponibile un aggiornamento del firmware
   *[other] Sono disponibili { $count } aggiornamenti del firmware
  }
fw-status-updates = { $count ->
    [one] Un aggiornamento del firmware
   *[other] { $count } aggiornamenti del firmware
  }
fw-restart-lead = Il firmware è stato aggiornato: { $names }.
fw-restart-body = Riavvia per completare l'installazione.
fw-shutdown-body = Spegni il computer e riaccendilo per completare l’installazione.
fw-this-computer = Questo computer
fw-fwupd-version = fwupd { $version }
fw-checked = Controllato { $when }
fw-never-checked = Aggiornamenti mai controllati
fw-check-now = Controlla ora
fw-checking = Controllo…
fw-retry = Riprova
fw-back = Torna al firmware
fw-busy = Su questo dispositivo è in corso un'altra operazione.
fw-empty-title = Il firmware non è disponibile
fw-empty-hint = Non è stato possibile leggere il servizio del firmware.
fw-error-title = Impossibile leggere il firmware di questo computer
fw-refresh-failed = Impossibile scaricare le informazioni sul firmware
fw-battery-low = La batteria è scarica
fw-battery-low-body = Collega il computer all'alimentazione per aggiornare il firmware.
fw-no-metadata = Ancora nessuna informazione sul firmware
fw-no-metadata-body = Controlla gli aggiornamenti per scaricare dal Linux Vendor Firmware Service ciò che è disponibile per i tuoi dispositivi.
fw-tab-devices = Dispositivi
fw-tab-security = Sicurezza
fw-tab-history = Cronologia
fw-group-internal = Nel computer
fw-group-external = Collegati
fw-no-devices = Nessun dispositivo
fw-no-devices-hint = fwupd non gestisce alcun dispositivo di questo computer.
fw-tag-reboot = Richiede riavvio
fw-tag-shutdown = Richiede spegnimento
fw-tag-ac = Richiede alimentazione
fw-tag-locked = Bloccato
fw-tag-fde = Cifratura del disco
fw-tag-emulated = Emulato
fw-tag-eol = Non più supportato
fw-tag-problem = Non pronto
fw-tag-failed = Ultimo aggiornamento non riuscito
fw-state-pending = In attesa del riavvio
fw-state-success = Aggiornato
fw-state-failed = Non riuscito
fw-state-needs-reboot = Riavvio necessario
fw-hsi-badge = Sicurezza HSI:{ $level }
fw-hsi-issue = Problema in esecuzione
fw-hsi-title = Host Security ID: HSI:{ $level }
fw-hsi-0 = Alcuni dei controlli di sicurezza più semplici del firmware non sono superati.
fw-hsi-1 = I controlli di sicurezza di base del firmware sono superati.
fw-hsi-2 = I controlli di sicurezza importanti del firmware sono superati.
fw-hsi-3 = I controlli di sicurezza estesi del firmware sono superati.
fw-hsi-4 = I controlli di sicurezza più severi del firmware sono superati.
fw-hsi-runtime-updates = Gli aggiornamenti del firmware arrivano da una fonte attendibile.
fw-hsi-runtime-attestation = Il firmware viene verificato mentre il computer è in uso.
fw-hsi-runtime-issue = È stato rilevato un problema mentre il computer è in uso.
fw-level-1 = Livello 1: protezione di base
fw-level-2 = Livello 2: protezione importante
fw-level-3 = Livello 3: protezione estesa
fw-level-4 = Livello 4: protezione del sistema
fw-level-runtime = Durante l'uso
fw-level-passed = { $passed } controlli su { $total } superati
fw-sec-pass = Superato
fw-sec-fail = Non superato
fw-sec-unknown = Sconosciuto
fw-learn-more = Scopri di più
fw-security-empty = Nessuna informazione sulla sicurezza
fw-security-empty-hint = Il firmware di questo computer non segnala attributi di sicurezza.
fw-events = Modifiche recenti
fw-events-hint = Cosa è cambiato nella sicurezza del firmware dall'ultima volta.
fw-result-enabled = Attivo
fw-result-not-enabled = Non attivo
fw-result-valid = Valido
fw-result-not-valid = Non valido
fw-result-locked = Bloccato
fw-result-not-locked = Non bloccato
fw-result-encrypted = Cifrato
fw-result-not-encrypted = Non cifrato
fw-result-tainted = Alterato
fw-result-not-tainted = Non alterato
fw-result-found = Trovato
fw-result-not-found = Non trovato
fw-result-supported = Supportato
fw-result-not-supported = Non supportato
fw-history = Aggiornamenti passati
fw-history-empty = Ancora nessun aggiornamento del firmware
fw-history-empty-hint = Gli aggiornamenti installati su questo computer compariranno qui.
fw-device-gone = Questo dispositivo non c'è più
fw-device-gone-hint = Forse è stato scollegato.
fw-releases-failed = Impossibile leggere le versioni di questo dispositivo
fw-locked = Questo dispositivo è bloccato
fw-locked-body = Sbloccalo per aggiornarne il firmware.
fw-unlock = Sblocca
fw-needs-activation = L'aggiornamento è installato ma non attivo
fw-needs-activation-body = Attivalo per usare il nuovo firmware.
fw-activate = Attiva
fw-cannot-update = Questo dispositivo non può essere aggiornato ora
fw-update-failed = Aggiornamento non installato:
fw-menu-verify = Verifica il firmware
fw-menu-store-checksums = Salva i checksum
fw-menu-clear-results = Cancella l'ultimo risultato
fw-menu-copy-id = Copia l'ID del dispositivo
fw-details = Dettagli
fw-detail-serial = Numero di serie
fw-detail-protocol = Protocollo
fw-detail-branch = Ramo
fw-detail-duration = L'aggiornamento richiede
fw-detail-id = ID del dispositivo
fw-detail-guids = Identificatori
fw-detail-guids-count = { $count ->
    [one] Un identificatore
   *[other] { $count } identificatori
  }
fw-duration-seconds = { $count ->
    [one] Circa un secondo
   *[other] Circa { $count } secondi
  }
fw-duration-minutes = { $count ->
    [one] Circa un minuto
   *[other] Circa { $count } minuti
  }
fw-strip-version = Versione
fw-strip-lowest = Minima consentita
fw-strip-bootloader = Bootloader
fw-strip-vendor = Produttore
fw-strip-plugin = Plugin
fw-last-update = Ultimo aggiornamento
fw-releases = Versioni
fw-releases-empty = Nessun'altra versione
fw-releases-empty-hint = Non c'è firmware disponibile per questo dispositivo.
fw-show-all = { $count ->
    [one] Mostra la versione
   *[other] Mostra tutte le { $count } versioni
  }
fw-show-fewer = Mostra meno
fw-install-version = Installa questa versione
fw-not-updatable = Questo dispositivo non può essere aggiornato.
fw-release-installed = Installata
fw-release-newer = Più recente
fw-release-older = Più vecchia
fw-release-trusted = Attendibile
fw-release-untrusted = Non firmata
fw-release-community = Community
fw-release-blocked = Bloccata
fw-release-fixes = Correzioni:
fw-urgency-medium = Urgenza media
fw-urgency-high = Urgenza alta
fw-urgency-critical = Urgenza critica
fw-kind-update = Aggiorna
fw-kind-downgrade = Installa la precedente
fw-kind-reinstall = Reinstalla
fw-confirm-update = Aggiornare { $name } alla { $version }?
fw-confirm-downgrade = Installare una versione più vecchia su { $name }?
fw-confirm-downgrade-body = La { $version } verrà sostituita da una versione più vecchia. Alcune correzioni di quella più recente andranno perse.
fw-confirm-reinstall = Installare di nuovo la { $version } su { $name }?
fw-confirm-reinstall-body = Questa versione è già installata.
fw-confirm-community = Questo firmware proviene dalla community, non dal produttore.
fw-confirm-fde = L'aggiornamento può cambiare ciò che sblocca il disco cifrato. Tieni a portata di mano la chiave di recupero.
fw-confirm-ac = Il computer deve essere collegato all'alimentazione.
fw-confirm-reboot = Il computer si riavvia per completare l'aggiornamento.
fw-confirm-shutdown = Il computer si spegne per completare l'aggiornamento.
fw-confirm-all-title = Installare { $count } aggiornamenti firmware?
fw-confirm-all-body = Questi aggiornamenti richiedono prima la tua conferma. Gli altri sono già in coda.
fw-confirm-all-item = { $name }: { $version }
fw-confirm-all-go = Installa tutto
fw-request-ok = Fatto
fw-agreement-title = Attivare { $name }?
fw-agreement-agree = Accetta e attiva
fw-file-title = Installa il firmware da un file
fw-file-body = { $file } può aggiornare questi dispositivi:
fw-file-install = Installa
fw-file-failed = Questo file non è utilizzabile
fw-file-close = Chiudi
fw-remotes-title = Firmware
fw-remotes-note = Dove fwupd cerca gli aggiornamenti del firmware.
fw-remote-refreshed = aggiornato { $when }
fw-remote-never = mai aggiornato
fw-remote-local = su questo computer
fw-updates-sub = Firmware
fw-updates-sub-vendor = Firmware · { $vendor }
shell-nav-firmware = Firmware
lists-verb-verified = Verificato
lists-verb-verifying = Verifica
lists-verb-refreshed = Controllato
lists-verb-refreshing = Controllo
## end firmware

## reviews: valutazioni e recensioni da ODRS
reviews-title = Recensioni
reviews-strip-label = Valutazione
reviews-count = { $count ->
    [one] { $count } recensione
   *[other] { $count } recensioni
}
reviews-sort-helpful = Più utili
reviews-sort-newest = Più recenti
reviews-none = Ancora nessuna recensione. Scrivi tu la prima.
reviews-source = Valutazioni e recensioni arrivano dall’Open Desktop Ratings Service (odrs.gnome.org), condiviso con GNOME Software.
reviews-by = di { $author }
reviews-version = versione { $version }
reviews-helpful = Utile
reviews-not-helpful = Non utile
reviews-report = Segnala
reviews-remove = Elimina
reviews-yours = La tua recensione
reviews-voted = Hai già votato questa recensione
reviews-working = Attendi…
reviews-show-all = Mostra tutte le { $count } recensioni
reviews-show-fewer = Mostra meno
reviews-failed = Il servizio ha rifiutato la richiesta: { $detail }
reviews-write = Scrivi una recensione
reviews-dialog-title = Recensisci { $name }
reviews-dialog-rating = Valutazione
reviews-dialog-name = Nome
reviews-dialog-name-placeholder = Mostrato con la recensione
reviews-dialog-summary = Titolo
reviews-dialog-summary-placeholder = Poche parole
reviews-dialog-text = Recensione
reviews-dialog-text-placeholder = Che cosa ne pensi di questa app?
reviews-dialog-note = La recensione è pubblica. Viene mostrata con questo nome, la tua lingua, la tua distribuzione e la versione dell’app.
reviews-send = Invia recensione
reviews-sending = Invio…
reviews-problem-stars = Scegli da 1 a 5 stelle.
reviews-problem-name = Inserisci un nome.
reviews-problem-short = Il titolo e la recensione devono avere almeno { $min } caratteri ciascuno.
reviews-problem-long = Il titolo può avere fino a { $summary } caratteri e la recensione fino a { $text }.
reviews-problem-markup = Il titolo e la recensione non possono contenere “<”.
## end reviews

## settings: le impostazioni dell'utente e le informazioni sull'app
shell-nav-settings = Impostazioni
settings-title = Impostazioni
settings-save-failed = Impossibile salvare le impostazioni: { $error }
settings-appearance-title = Aspetto
settings-style = Stile
settings-style-hint = Colori chiari o scuri
settings-style-system = Segui il sistema
settings-style-light = Chiaro
settings-style-dark = Scuro
settings-text-size = Dimensione del testo
settings-text-size-hint = Ctrl+Più e Ctrl+Meno la cambiano da qualsiasi pagina
settings-text-follow = Segui il sistema ({ $percent }%)
settings-language-title = Lingua
settings-language = Lingua
settings-language-hint = Menu, pulsanti e messaggi
settings-language-follow = Segui il sistema
settings-language-note = Le descrizioni delle app arrivano dal catalogo e continuano a seguire la lingua del sistema.
settings-background-title = Esecuzione in background
settings-background = Resta in esecuzione in background
settings-background-hint = Continua a cercare aggiornamenti dopo la chiusura della finestra
settings-keyboard-title = Tastiera
settings-shortcuts = Scorciatoie da tastiera
settings-shortcuts-hint = Mostra tutte le scorciatoie
settings-shortcuts-show = Mostra
settings-about-title = Informazioni su emporio
settings-about-tagline = Un centro software per app Flatpak, aggiornamenti del sistema e del firmware
settings-about-version = Versione { $version }
settings-about-author = Autore
settings-about-license = Licenza
settings-about-translations = Traduzioni
settings-about-website = Sito web
settings-about-report = Segnala un problema
## end settings
