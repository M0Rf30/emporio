## emporio: English messages. Ids are `<area>-<what>`; add new ones at the end of their area.

## core: safety, permissions, sizes, transactions and other text built in emporio-core
core-rating-safe = Safe
core-rating-potentially-unsafe = Potentially unsafe
core-rating-unsafe = Unsafe
core-safety-summary-isolated = Runs in a sandbox with no access to your files, devices or other apps.
core-safety-summary-limited = Runs in a sandbox with limited access.
core-safety-summary-beyond = Has access that goes beyond a regular sandbox.
core-safety-summary-escape = Can reach your files or system services and may leave the sandbox.
core-mode-read-only = read-only
core-mode-read-write = read and write
core-mode-create = read and write, created if missing
core-path-all-files = All files
core-path-host-os = Host operating system
core-path-host-etc = Host /etc
core-path-home = Home folder
core-path-desktop = Desktop
core-path-documents = Documents
core-path-downloads = Downloads
core-path-music = Music
core-path-pictures = Pictures
core-path-public = Public
core-path-templates = Templates
core-path-videos = Videos
core-path-config = Config folder
core-path-data = Data folder
core-path-cache = Cache folder
core-finding-escape-title = Can leave the sandbox
core-finding-escape-text = Can run any command on your system through the Flatpak service, so the sandbox does not protect you from it.
core-finding-bus-title = Unrestricted access to system services
core-finding-bus-text = Can talk to every service on the session or system bus, without the filtering sandboxed apps get.
core-finding-all-devices-title = Can access all devices
core-finding-all-devices-text = Can use every device on your system, including webcams, microphones and storage.
core-finding-devices-title = Can access devices
core-finding-devices-text = Can use some devices directly, such as USB hardware or raw input.
core-finding-virtualization-title = Can use virtualization
core-finding-virtualization-text = Can run virtual machines with hardware acceleration.
core-finding-x11-title = Uses the legacy windowing system
core-finding-x11-text = Can see and control other windows and read the keyboard while it is open.
core-finding-ssh-title = Can use your SSH keys
core-finding-ssh-text = Can sign in to servers with the keys in your SSH agent.
core-finding-gpg-title = Can use your GPG keys
core-finding-gpg-text = Can sign and decrypt with the keys in your GPG agent.
core-finding-debug-title = Can use debugging system calls
core-finding-debug-text = Allowed the system calls of tools such as perf, strace and gdb, which weaken the sandbox.
core-finding-session-title = Can talk to session services
core-finding-session-text = Can talk to other programs in your session.
core-finding-system-title = Can talk to system services
core-finding-system-text = Can talk to services that run with system privileges.
core-finding-audio-title = Can play and record audio
core-finding-audio-text = Can use your speakers and microphone.
core-finding-smartcards-title = Can use smartcards
core-finding-smartcards-text = Can talk to smartcard readers.
core-finding-bluetooth-title = Can use Bluetooth
core-finding-bluetooth-text = Can talk to Bluetooth devices.
core-finding-canbus-title = Can use the CAN bus
core-finding-canbus-text = Can talk to vehicle and industrial networks.
core-finding-network-title = Can access the internet
core-finding-network-text = Can send and receive data over the network.
core-finding-all-files-rw-title = Can read and change all your files
core-finding-all-files-rw-text = Has access to every file on your system, as you do.
core-finding-all-files-ro-title = Can read all your files
core-finding-all-files-ro-text = Can read every file on your system, but not change them.
core-finding-home-rw-title = Can read and change your personal files
core-finding-home-rw-text = Has access to everything in your home folder.
core-finding-home-ro-title = Can read your personal files
core-finding-home-ro-text = Can read everything in your home folder, but not change it.
core-finding-system-files-title = Can access system files
core-finding-system-files-rw-text = Can change system files or the Flatpak installation.
core-finding-system-files-ro-text = Can read system files and the Flatpak installation.
core-finding-folders-title = Can access specific folders
core-finding-folders-text = Can read or change files in the folders listed.
core-token-shared-network = Network
core-token-shared-ipc = Inter-process communication
core-token-sockets-x11 = X11 windowing system
core-token-sockets-fallback-x11 = X11, when Wayland is unavailable
core-token-sockets-wayland = Wayland windowing system
core-token-sockets-inherit-wayland-socket = Wayland, from the parent app
core-token-sockets-pulseaudio = Audio
core-token-sockets-session-bus = Whole session bus
core-token-sockets-system-bus = Whole system bus
core-token-sockets-ssh-auth = SSH agent
core-token-sockets-gpg-agent = GPG agent
core-token-sockets-pcsc = Smartcards
core-token-sockets-cups = Printing
core-token-sockets-pipewire = PipeWire
core-token-devices-all = All devices
core-token-devices-dri = Graphics acceleration
core-token-devices-kvm = Virtualization (KVM)
core-token-devices-shm = Shared memory
core-token-devices-usb = USB devices
core-token-devices-input = Input devices
core-token-features-devel = Development tools (ptrace, perf)
core-token-features-multiarch = 32-bit libraries
core-token-features-bluetooth = Bluetooth
core-token-features-canbus = CAN bus
core-token-features-per-app-dev-shm = Private shared memory
core-group-shared = Shared
core-group-sockets = Sockets
core-group-devices = Devices
core-group-filesystem = File system
core-group-session-bus = Session bus
core-group-system-bus = System bus
core-group-features = Features
core-group-persistent = Persistent folders
core-flag-shared = Share
core-flag-sockets = Sockets
core-flag-devices = Devices
core-flag-features = Features
core-known-shared-network = Network
core-known-shared-ipc = Inter-process communication
core-known-sockets-wayland = Wayland windowing system
core-known-sockets-x11 = X11 windowing system
core-known-sockets-fallback-x11 = X11 when Wayland is not available
core-known-sockets-pulseaudio = PulseAudio sound server
core-known-sockets-session-bus = Whole D-Bus session bus
core-known-sockets-system-bus = Whole D-Bus system bus
core-known-sockets-ssh-auth = Secure Shell agent
core-known-sockets-gpg-agent = GPG agent
core-known-sockets-pcsc = Smart cards
core-known-sockets-cups = Printing system
core-known-sockets-inherit-wayland-socket = Inherit the Wayland socket
core-known-devices-dri = GPU acceleration
core-known-devices-input = Input devices
core-known-devices-usb = USB devices
core-known-devices-kvm = Virtualization
core-known-devices-shm = Shared memory
core-known-devices-all = All devices, cameras included
core-known-features-devel = Development system calls, such as ptrace
core-known-features-multiarch = Programs for other architectures
core-known-features-bluetooth = Bluetooth
core-known-features-canbus = Controller Area Network bus
core-known-features-per-app-dev-shm = Shared memory with the app's other instances
core-bus-session = Session bus
core-bus-system = System bus
core-grant-named = { $label } ({ $name })
core-grant-flag-other = { $group }: { $name }
core-grant-path-write = { $path }: write access
core-grant-path-read = { $path }: read
core-grant-path-read-write = { $path }: read and write
core-grant-bus-session = { $name } on the session bus ({ $policy })
core-grant-bus-system = { $name } on the system bus ({ $policy })
core-parse-mode = the mode after ':' must be ro, rw or create
core-parse-path-chars = a path cannot be empty or contain ';', ':' or control characters
core-parse-path-parent = a path cannot contain '..'
core-parse-path-form = use an absolute path, ~/…, home, host, host-os, host-etc or xdg-…
core-parse-bus-name = a bus name looks like org.example.Name, or org.example.* for a prefix
core-parse-env-form = write the variable as NAME=value
core-parse-env-name = a variable name has letters, digits and '_', and no leading digit
core-parse-env-value = a value cannot contain control characters
core-parse-persistent = a persistent path is relative to the home folder, without '..' or ';'
core-portal-background-label = Run in the background
core-portal-background-text = Keep running without a window, and start at login
core-portal-notifications-label = Notifications
core-portal-notifications-text = Show notifications
core-portal-camera-label = Camera
core-portal-camera-text = Use the camera
core-portal-microphone-label = Microphone
core-portal-microphone-text = Record audio
core-portal-speakers-label = Speakers
core-portal-speakers-text = Play audio
core-portal-location-label = Location
core-portal-location-text = Find out where you are
core-portal-screenshot-label = Screenshots
core-portal-screenshot-text = Take screenshots without asking
core-error-parse = parse error: { $detail }
core-error-network = network error: { $detail }
core-error-flatpak = flatpak: { $detail }
core-error-unauthorized = not signed in to Flathub, or the session expired
core-flatpak-exit-status = flatpak exited with status { $code }
core-flatpak-signal = flatpak was terminated by a signal
core-flatpak-not-found = the flatpak command was not found
core-error-sysupdate = system update: { $detail }
core-sysupdate-not-authorized = not authorized to change the system
core-sysupdate-exit-status = the update exited with status { $code }
core-sysupdate-timeout = the system service did not answer
core-rpmostree-updated = { $version } (updated)
core-sysupdate-unavailable = this system cannot be updated from here (no systemd-sysupdate)
core-sysupdate-lost = the system update service stopped responding
core-sysupdate-busy = the system update service is busy with another job
core-sysupdate-downloading = Downloading…
core-sysupdate-installing = Installing…
core-sysupdate-vacuuming = Removing old versions…
core-sysupdate-feature = Applying the optional feature…
core-sysupdate-vacuumed-none = No old versions to remove.
core-sysupdate-vacuumed = { $count ->
    [one] Removed one old version.
   *[other] Removed { $count } old versions.
  }
core-error-firmware = firmware: { $detail }
core-firmware-not-authorized = not authorized to update firmware
core-firmware-timeout = the firmware service did not answer
core-firmware-unavailable = this system has no firmware updates (fwupd is not installed)
core-firmware-lost = the firmware service stopped responding
core-firmware-no-source = there is no firmware file to install
core-firmware-checksum-mismatch = the downloaded firmware does not match its checksum and was not installed
core-firmware-checksum-missing = the firmware has no checksum to check it against and was not installed
core-firmware-too-large = the firmware download is larger than expected and was stopped
core-firmware-refreshed = refreshed { $count } firmware remotes
core-firmware-battery-low = the battery is at { $level }%, and this update needs at least { $threshold }% (or the charger plugged in)
core-firmware-device-battery-low = the device’s battery is at { $level }%, and this update needs at least { $threshold }%
core-firmware-downloading = Downloading…
core-firmware-installing = Installing…
core-firmware-verifying = Verifying…
core-firmware-activating = Activating…
core-firmware-unlocking = Unlocking…
core-firmware-clearing = Clearing the result…
core-firmware-remote = Changing the firmware source…
core-firmware-refreshing = Refreshing firmware information…
core-firmware-status-loading = Loading…
core-firmware-status-decompressing = Decompressing…
core-firmware-status-restarting = Restarting the device…
core-firmware-status-writing = Writing firmware…
core-firmware-status-verifying = Verifying firmware…
core-firmware-status-scheduling = Scheduling the update…
core-firmware-status-reading = Reading from the device…
core-firmware-status-erasing = Erasing…
core-firmware-status-waiting-auth = Waiting for authentication…
core-firmware-status-busy = The device is busy…
core-firmware-status-waiting-user = Waiting for you…
core-firmware-request-do-not-power-off = Do not turn off the computer or remove the device while the update is running.
core-firmware-request-replug-install = Unplug the device and plug it back in to install the update.
core-firmware-request-replug-power = Unplug the device, then plug it back in to its charger.
core-firmware-request-remove-replug = Unplug the device and plug it back in to continue.
core-firmware-request-remove-usb-cable = Unplug the USB cable from the device.
core-firmware-request-insert-usb-cable = Plug the USB cable into the device.
core-firmware-request-press-unlock = Press the unlock button on the device.
core-firmware-request-activate = The device must be restarted to finish the update.
core-firmware-problem-system-power-too-low = The battery is too low to update.
core-firmware-problem-unreachable = The device cannot be reached.
core-firmware-problem-power-too-low = The device’s battery is too low to update.
core-firmware-problem-update-pending = An update is already waiting for a restart.
core-firmware-problem-require-ac-power = Plug in the charger to update.
core-firmware-problem-lid-is-closed = Open the lid to update.
core-firmware-problem-is-emulated = The device is emulated.
core-firmware-problem-missing-license = A license is needed to update this device.
core-firmware-problem-system-inhibit = Another program is preventing updates right now.
core-firmware-problem-update-in-progress = An update is already in progress.
core-firmware-problem-in-use = The device is in use.
core-firmware-problem-display-required = A display must be connected to update.
core-firmware-problem-lower-priority = Another source provides this device’s firmware.
core-firmware-problem-insecure-platform = The system’s security settings do not allow updating this device.
core-firmware-problem-firmware-locked = The firmware is locked.
core-eol-default = No longer maintained
core-ref-no-group = not a flatpakref: no [{ $group }] group
core-ref-no-name = flatpakref without a Name
core-ref-bad-name = invalid application name “{ $name }”
core-ref-bad-branch = invalid branch “{ $branch }”
core-ref-empty = empty reference
core-ref-bad-id = invalid appstream id in “{ $arg }”
core-ref-bad-uri = invalid file URI “{ $arg }”
core-ref-bad-scheme = unsupported URI scheme “{ $scheme }”
core-ref-too-large = the flatpakref file is too large
core-bundle-prefix = not a flatpak bundle: { $why }
core-bundle-big-endian = big-endian bundles are not supported
core-bundle-no-ref = no ref in its metadata
core-bundle-bad-ref = unexpected ref “{ $full }”
core-bundle-too-short = too short
core-bundle-no-metadata = no metadata dictionary
core-bundle-bad-dict = malformed metadata dictionary
core-bundle-bad-entry = malformed metadata entry
core-auth-paste-address = Paste the whole address of the page the browser ended on.
core-auth-wrong-host = That address is not on { $host }.
core-auth-refused = The provider refused the sign-in ({ $error }).
core-auth-no-code = That address has no sign-in code. Paste the one the browser shows after you allowed access.
core-auth-default-name = Flathub user
core-auth-no-provider = Flathub sent no provider address.
core-auth-bad-provider = Flathub sent an unexpected provider address.
core-auth-no-state = Flathub's provider address has no state.
core-auth-unknown-method = Unknown sign-in method “{ $method }”.
core-auth-start-failed = Flathub could not start the sign-in: { $detail }
core-auth-no-session-start = Flathub did not start a session for the sign-in.
core-auth-other-signin = That address belongs to another sign-in. Start again and use the page that opens.
core-auth-refused-detail = Flathub refused the sign-in: { $detail }
core-auth-expired = That address is too old or was already used. Choose how to sign in again and bring back the new one.
core-auth-email-used = Another Flathub account already uses the e-mail address of this login. Sign in with the provider you used for that account.
core-auth-account-unavailable = This Flathub account was blocked or deleted.
core-auth-terms = This provider wants you to accept its terms of service first. Open its website, accept them, then sign in again.
core-auth-no-session = Flathub did not return a session.
core-auth-not-accepted = Flathub did not accept the new session. Try again.
core-http-flathub = Flathub: { $detail }
core-invalid-app-id = invalid application id “{ $app_id }”
## end core

## shell: sidebar, top bar, tab bar, banners, shortcuts, notifications, CLI
shell-nav-explore = Explore
shell-nav-curated = Curated
shell-nav-bookmarks = Bookmarks
shell-nav-installed = Installed
shell-nav-updates = Updates
shell-nav-activity = Activity
shell-nav-permissions = Permissions
shell-nav-repositories = Repositories
shell-nav-account = Account
shell-nav-group-discover = Discover
shell-nav-group-computer = This computer
shell-nav-group-manage = Manage
shell-more = More
shell-search-placeholder = Search apps, developers and categories
shell-back = Back
shell-install-file = Install from file
shell-refresh = Refresh
shell-refresh-failed = Couldn't refresh the app catalog: { $error }
shell-flatpak-check = Check again
shell-dismiss = Dismiss
shell-flatpak-missing = Flatpak isn't installed.
shell-flatpak-missing-body = You can browse the catalog, but installing and updating are off until it is.
shell-no-flatpak = flatpak not found
shell-tag-get = Get
shell-tag-install = Install
shell-tag-open = Open
shell-tag-update = Update
shell-tag-updating = Updating { $percent }%
shell-tag-installing = Installing { $percent }%
shell-tag-removing = Removing…
shell-tag-queued = Queued
shell-tag-queued-position = Queued · #{ $position }
shell-tag-retry = Retry
shell-background-reason = Keep checking for updates and finish the ones that are running
shell-see-all = See all
shell-decimal-separator = .
shell-file-chooser-failed = Could not open the file chooser: { $error }
shell-drop-file = Drop a .flatpakref, .flatpak or firmware .cab file to install it, or a .flatpakrepo to add a repository.
shell-loading-image = Loading image…
shell-installation-not-found = installation not found
shell-job-installing = Installing { $name }
shell-job-updating = Updating { $name }
shell-job-updating-all = Updating all applications
shell-origin-file = Installed from a file. It won’t receive updates.
shell-origin-disabled = Its remote “{ $remote }” is disabled. It won’t receive updates.
shell-notify-title = Updates available
shell-notify-all-new = { $count ->
    [one] One application can be updated.
   *[other] { $count } applications can be updated.
  }
shell-notify-some-new = { $new ->
    [one] One update is new, { $total } in total can be updated.
   *[other] { $new } updates are new, { $total } in total can be updated.
  }
shell-cli-search-needs-query = --search needs a query
shell-cli-unknown-option = unknown option { $option }
shell-cli-error = emporio: { $message }
    Try “emporio --help”.
shell-cli-forward-failed = emporio: could not reach the running instance: { $error }
shell-cli-usage =
    Usage: emporio [OPTION...] [PATH|URI...]

    A Flatpak app store.

    Arguments:
      PATH|URI        a .flatpakref or .flatpak file, a .flatpakref URL (https://, flatpak+https://),
                      or appstream:ID

    Options:
      --no-window     run in the background without opening a window
      --search QUERY  open the window on the results for QUERY
      -h, --help      show this help
      --version       show the version

    An already running instance receives the arguments and the new process exits.
shell-forward = Forward
shell-home = Home
shell-keys-title = Keyboard shortcuts
shell-keys-close = Close
shell-keys-group-navigation = Moving around
shell-keys-group-search = Search
shell-keys-group-lists = Installed and Updates
shell-keys-group-app = App page
shell-keys-group-general = General
shell-keys-back = Go back
shell-keys-forward = Go forward
shell-keys-home = Go to the first page
shell-keys-prev-page = Previous page in the sidebar
shell-keys-next-page = Next page in the sidebar
shell-keys-jump = Open one of the first nine pages
shell-keys-focus = Move between controls
shell-keys-activate = Press the focused control
shell-keys-close-dialog = Close a dialog or menu
shell-keys-search = Search
shell-keys-search-open = Open the best match
shell-keys-list-move = Select the app above or below
shell-keys-list-jump = Skip a page, or go to the first or last app
shell-keys-list-open = Open the selected app
shell-keys-list-tag = Run the selected app’s button
shell-keys-shots = Previous or next screenshot
shell-keys-install-file = Install from file
shell-keys-refresh = Refresh
shell-keys-settings = Settings
shell-keys-text-bigger = Bigger text
shell-keys-text-smaller = Smaller text
shell-keys-text-reset = Text size of the system
shell-keys-shortcuts = Keyboard shortcuts
shell-keys-close-window = Close the window
shell-keys-quit = Quit
## end shell

## explore: Explore, categories, collections, search
explore-category-audio-video = Audio & Video
explore-category-audio = Audio
explore-category-video = Video
explore-category-development = Development
explore-category-education = Education
explore-category-game = Games
explore-category-graphics = Graphics
explore-category-network = Internet
explore-category-office = Office
explore-category-science = Science
explore-category-settings = Settings
explore-category-system = System
explore-category-utility = Utilities
explore-top-charts = Top charts
explore-trending-now = Trending now
explore-new-updated = New and updated
explore-apps = Apps
explore-thousands-sep = ,
explore-decimal-sep = .
explore-apps-count = { $count ->
    [one] { $shown } app
   *[other] { $shown } apps
}
explore-apps-count-more = { $shown }+ apps
explore-categories-count = { $count ->
    [one] { $count } category
   *[other] { $count } categories
}
explore-month-short = { $month ->
    [1] Jan
    [2] Feb
    [3] Mar
    [4] Apr
    [5] May
    [6] Jun
    [7] Jul
    [8] Aug
    [9] Sep
    [10] Oct
    [11] Nov
   *[12] Dec
}
explore-month-long = { $month ->
    [1] January
    [2] February
    [3] March
    [4] April
    [5] May
    [6] June
    [7] July
    [8] August
    [9] September
    [10] October
    [11] November
   *[12] December
}
explore-date-short = { $day } { $month }
explore-date-short-year = { $day } { $month } { $year }
explore-date-long = { $day } { $month }
explore-flathub-missing = The remote “flathub” is not set up on this computer
explore-tip-install = Install { $name }
explore-tip-open = Open { $name }
explore-tip-update = Update { $name }
explore-tip-retry = Try { $name } again
explore-tip-progress = Show progress in Activity
explore-retry = Retry
explore-offline-title = Couldn’t reach Flathub.
explore-offline-body = Showing the apps on this computer.
explore-latest-release = Latest release
explore-app-of-day-dated = App of the day · { $day }
explore-app-of-day = App of the day
explore-app-of-week = App of the week
explore-scroll-left = Scroll left
explore-scroll-right = Scroll right
explore-installs-month = { $count } installs / month
explore-fewer-categories = Fewer categories
explore-all-categories = All categories
explore-browse-by-category = Browse by category
explore-category-empty-title = No apps in this category
explore-category-empty-body = The catalog lists nothing here yet. Refresh it, or look through the other categories.
explore-browse-categories = Browse categories
explore-collection-offline-title = Couldn’t reach Flathub
explore-collection-offline-body = This list comes from Flathub. Check the connection and try again.
explore-collection-empty-title = Nothing here right now
explore-collection-empty-body = Flathub returned no apps for this list.
explore-back-to-explore = Back to Explore
explore-results-for = Results for “{ $query }”
explore-no-match-title = No apps match “{ $query }”
explore-no-match-body = Check the spelling, or look through the categories.
explore-best-match = Best match
## end explore

## preinstall: apps the distributor recommends (Installed page)
preinstall-title = Recommended by your system: { $count } { $count ->
    [one] app
   *[other] apps
}
preinstall-and-more = { $count ->
    [one] { $names } and 1 more
   *[other] { $names } and { $count } more
}
preinstall-install-all = Install all
preinstall-queued = Queued
preinstall-installing = Installing…
preinstall-progress = Installing… { $percent }%
preinstall-job = Installing the apps your system recommends
## end preinstall

## page: app page, safety card, add-ons, details, file install confirmation
page-url-homepage = Website
page-url-bug-tracker = Report an issue
page-url-donation = Donate
page-url-help = Help
page-url-translate = Translate
page-url-source = Source code
page-url-contact = Contact
page-url-other = More information
page-scope-user = User
page-scope-system = System
page-month = { $month ->
    [1] Jan
    [2] Feb
    [3] Mar
    [4] Apr
    [5] May
    [6] Jun
    [7] Jul
    [8] Aug
    [9] Sep
    [10] Oct
    [11] Nov
   *[12] Dec
}
page-date = { $day } { $month } { $year }
page-license-proprietary = Proprietary
page-license-and = and { $rest }
page-retry = Retry
page-open-repositories = Open Repositories
page-load-failed = Couldn’t load { $id }.
page-unavailable-title = This app isn’t available right now
page-unavailable-body = Check your connection and the repositories, then try again.
page-eol = This app is no longer maintained.
page-file-banner-title = From a file on this computer.
page-file-exported = Exported from { $origin }. Check what it can access, then install it.
page-file-check = Check what it can access, then install it.
page-file-url = It installs from { $url }. Check what it can access first.
page-reinstall-title = Reinstalling { $name }
page-reinstall-button = Get updates from { $title }
page-verified = Verified by Flathub
page-install-line = { $scope ->
    [system] System install
   *[user] User install
 } · from { $source }
sources-count = { $count ->
    [one] { $count } source
   *[other] { $count } sources
}
page-sources-tip = Choose which remote, branch or installation to use
page-source-installed = Installed
page-source-installed-from = Installed from { $remote }
page-also-installed = Also installed: { $copies }
page-source-file-short = a file
page-source-file = A file on this computer
page-waiting = Waiting for other jobs
page-job-installing = Installing { $name }
page-job-updating = Updating { $name }
page-job-removing = Removing { $name }
page-tip-install-file = Install { $name } from the file
page-tip-install-from = Install { $name } from { $source }
page-tip-install-from-size = Install { $name } from { $source }, { $size }
page-tip-update = Update { $name }
page-tip-open = Open { $name }
page-tip-retry = Try again: { $name }
page-remote-missing = The remote “{ $remote }” is not configured
page-open = Open
page-cancel = Cancel
page-more = More
page-menu-permissions = Permissions
page-menu-copied = Copied
page-menu-copy-command = Copy install command
page-menu-copy-id = Copy app ID
page-menu-flathub = Open on flathub.org
page-menu-uninstall = Uninstall…
page-uninstall-title = Uninstall { $name }?
page-uninstall-body = It is removed from this computer. Its settings and data stay in ~/.var/app/{ $id }.
page-uninstall-body-data = It is removed from this computer, together with its settings and data in ~/.var/app/{ $id }.
page-uninstall-body-no-data = It is removed from this computer.
page-uninstall-delete-data = Also delete settings and data
page-uninstall-confirm = Uninstall
page-strip-safety = Safety
page-strip-no-access = No access beyond the sandbox
page-strip-size-on-disk = Size on disk
page-strip-download-size = Download size
page-strip-on-disk = { $size } on disk
page-strip-license = License
page-strip-updated = Updated
page-strip-version = Version
page-strip-version-sub = version { $version }
page-strip-downloads = Downloads
page-strip-all-time = all time
page-strip-age = Age rating
page-strip-flags = { $count ->
    [0] no content flags
    [one] { $count } content flag
   *[other] { $count } content flags
}
page-shot-prev = Previous screenshot
page-shot-next = Next screenshot
page-shot-open = View full size
page-shot-close = Close
page-about = About
page-show-more = Show more
page-show-less = Show less
page-whats-new = What’s new
page-latest-only = Latest only
page-all-versions = All versions
page-details = Details
page-detail-developer = Developer
page-detail-version = Version
page-detail-license = License
page-detail-source = Source
page-detail-installation = Installation
page-detail-runtime = Runtime
page-detail-ref = Ref
page-detail-app-id = App ID
page-safety = Safety
page-safety-not-installed = Permissions are listed once the app is installed.
page-safety-load-failed = Permissions could not be loaded: { $error }
page-safety-edit = Edit permissions
page-safety-hide-details = Hide details
page-safety-show-details = Details
page-safety-all = All permissions
page-safety-overridden = Includes changes from Flatpak overrides.
page-safety-none = No access beyond the sandbox is granted.
page-addons = Add-ons
page-addons-installed = Installed
page-addons-remove = Remove
page-addons-install = Install { $name }
page-addons-show-fewer = Show fewer
page-addons-show-all = { $count ->
    [one] Show { $count } add-on
   *[other] Show all { $count } add-ons
}
## end page

## mime: default app for file types and links, on the app page
mime-title = Default app for
mime-browser = Web browser
mime-email = Email
mime-pdf = PDF documents
mime-documents = Documents
mime-images = Images
mime-video = Video
mime-audio = Audio
mime-text = Text files
mime-archives = Archives
mime-other = Other file types
mime-make-default = Make default
mime-is-default = Default
mime-saving = Saving…
mime-status-default = { $count ->
    [one] Default for this type
   *[other] Default for all { $count } types
}
mime-status-partial = Default for { $set } of { $count } types
mime-status-partial-others = Default for { $set } of { $count } types; the rest open with { $apps }
mime-status-others = Opens with { $apps }
mime-status-none = No default app set
mime-error = Could not change the default app: { $detail }
## end mime

## lists: Installed, Updates, Activity
lists-scope-user = User
lists-scope-system = System
lists-from-file = From file
lists-today = Today
lists-yesterday = Yesterday
lists-verb-updated = Updated
lists-verb-updating = Updating
lists-verb-removed = Removed
lists-verb-removing = Removing
lists-verb-added = Added
lists-verb-adding = Adding
lists-verb-changed = Changed
lists-verb-changing = Changing
lists-verb-installed = Installed
lists-verb-installing = Installing
lists-err-disk = Not enough disk space.
lists-err-auth = Authorization was cancelled. System installs ask for your password.
lists-err-network = Couldn’t reach the network.
lists-err-checksum = The download did not match its checksum.
lists-err-repo = The repository could not be reached.
lists-installed = Installed
lists-apps-count = { $count } { $count ->
    [one] app
   *[other] apps
}
lists-runtimes-count = { $count } { $count ->
    [one] runtime
   *[other] runtimes
}
lists-apps-count-of = { $shown } of { $count } { $count ->
    [one] app
   *[other] apps
}
lists-runtimes-count-of = { $shown } of { $count } { $count ->
    [one] runtime
   *[other] runtimes
}
lists-on-disk = { $size } on disk
lists-filter-apps = Filter installed apps
lists-filter-runtimes = Filter installed runtimes
lists-tab-apps = Apps
lists-tab-runtimes = Runtimes
lists-empty-runtimes-title = No runtimes installed
lists-empty-runtimes-hint = Runtimes arrive with the apps that need them.
lists-empty-apps-title = Nothing installed yet
lists-empty-apps-hint = Apps you install from Explore show up here.
lists-browse = Browse apps
lists-clear-filter = Clear filter
lists-no-match-apps = No apps match “{ $query }”
lists-no-match-runtimes = No runtimes match “{ $query }”
lists-col-name = Name
lists-col-version = Version
lists-col-size = Size
lists-col-source = Source
lists-col-update-size = Update size
lists-runtime-sub = Runtime · { $arch }
lists-updating-title = Updating { $name }
lists-removing-title = Removing { $name }
lists-more = More
lists-menu-open = Open
lists-menu-details = Details
lists-menu-permissions = Permissions
lists-menu-copy-id = Copy app ID
lists-menu-remove = Remove
lists-updates = Updates
lists-checking = Checking…
lists-check-now = Check now
lists-already-checking = Already checking
lists-update-all = Update all
lists-updates-count = { $count } { $count ->
    [one] update
   *[other] updates
}
lists-check-failed = Could not check for updates.
lists-cannot-check = Cannot check for updates
lists-unknown-title = Updates are unknown
lists-unknown-hint = Your apps are unchanged. Try again in a moment.
lists-last-checked-today = Last checked at { $time }.
lists-last-checked-yesterday = Last checked yesterday at { $time }.
lists-last-checked-date = Last checked { $day } at { $time }.
lists-file-no-updates-hint = Apps installed from a file don’t receive updates.
lists-up-to-date = Everything is up to date
lists-file-no-updates = No updates are available for apps installed from a file.
lists-hide-notes = Hide release notes
lists-show-notes = Show release notes
lists-whats-new = What’s new in { $version }
lists-waiting = Waiting for the current operation · { $scope }
lists-running-count = { $count } running
lists-queued-count = { $count } queued
lists-activity = Activity
lists-activity-empty-title = Nothing has happened yet
lists-activity-empty-hint = Installs, updates and removals appear here, with their results.
lists-cancel = Cancel
lists-running = Running
lists-history = History
lists-clear-history = Clear history
lists-failed = Failed
lists-cancelled = Cancelled
lists-cancelled-detail = Cancelled before it finished.
## end lists

## sysapps: apps that ship with the operating system
sysapps-title = Included with the system
sysapps-source = Operating system
sysapps-updated-with-os = Updated with the operating system
sysapps-launch-failed = { $name } could not be started.
## end sysapps

## system: Permissions, Repositories, Account, Bookmarks, Curated
system-try-again = Try again
system-perms-not-installed = The app is not installed.
system-perms-no-user-install = The user installation could not be found: HOME is not set.
system-perms-no-home = HOME is not set
system-perms-save-failed = The permissions could not be saved: { $error }
system-perms-portal-save-failed = The portal permission could not be saved: { $error }
system-perms-restrict-failed = The new permissions could not be restricted: { $error }
system-perms-updating = Updating { $name }
system-perms-mode-off = Off
system-perms-mode-read-only = Read-only
system-perms-mode-read-write = Read & write
system-perms-mode-create = Create
system-perms-bus-none = None
system-perms-bus-see = See
system-perms-bus-talk = Talk
system-perms-bus-own = Own
system-perms-changed = Changed
system-perms-add = Add
system-perms-title-all = Permissions of all apps
system-perms-title-app = Permissions of { $name }
system-perms-reset = Reset to defaults
system-perms-nothing-changed = Nothing was changed
system-perms-network = Network
system-perms-sockets = Sockets
system-perms-read-failed = Couldn't read the permissions.
system-perms-intro-global = Changes here apply to every app, below each app's own changes. They take effect the next time an app starts.
system-perms-intro-app = Changes are saved as your overrides and take effect the next time the app starts. “Reset to defaults” goes back to what the app asks for.
system-perms-per-app = Permissions per app
system-perms-per-app-hint = Pick an app to change what only that app may do.
system-perms-no-apps = No apps installed yet.
system-perms-no-apps-hint = Install an app and its permissions will be listed here.
system-perms-filesystem = Filesystem
system-perms-filesystem-hint = Folders outside the sandbox. “Create” also makes the folder when it is missing.
system-perms-set-by-app = Set by the app
system-perms-remove = Remove
system-perms-persistent = Persistent folders
system-perms-persistent-hint = Folders of the sandbox's home kept in the app's own data.
system-perms-restore = Restore
system-perms-unset = Unset
system-perms-env-unset = unset
system-perms-environment = Environment
system-perms-bus-hint = D-Bus names the app may see, talk to or own. New names are added with Talk.
system-perms-portals = Portals
system-perms-portals-unavailable = The permission store is not available.
system-perms-portals-hint = Answers to the questions apps ask through the desktop. “Ask” lets the app ask again.
system-perms-portal-ask = Ask
system-perms-portal-allow = Allow
system-perms-portal-deny = Deny
system-perms-update-restricted = Update, keep restricted
system-perms-update-new-grants = This update asks for new permissions.
system-remotes-user-installation = User installation
system-remotes-system-installation = System installation
system-remotes-add-flathub = Add Flathub
system-remotes-adding-flathub = Adding Flathub
system-remotes-title = Repositories
system-remotes-intro = Apps come from these repositories. A switched-off repository stays configured, but its apps are hidden and not updated.
system-remotes-working = Working…
system-remotes-switching-off = Switching off { $name }
system-remotes-switching-on = Switching on { $name }
system-remotes-remove = Remove
system-remotes-uninstall-and-remove = Uninstall { $count } and remove
system-remotes-removing = Removing the repository { $name }
system-remotes-cancel = Cancel
system-remotes-badge-user = User
system-remotes-badge-system = System
system-remotes-installed-count = { $count } installed
system-remotes-off = Off
system-remotes-for-me = For me
system-remotes-for-everyone = For everyone
system-remotes-name-invalid = Give the repository a name: letters, digits, '-', '_' and '.'
system-remotes-name-taken = A repository named { $name } is already added to this installation. Pick another name.
system-remotes-adding = Adding the repository { $name }
system-remotes-add = Add
system-remotes-address = Address
system-remotes-address-placeholder = https://example.org/repo.flatpakrepo, or a file path
system-remotes-name = Name (optional, taken from the file name)
system-remotes-add-title = Add a repository
system-remotes-add-hint = From a .flatpakrepo address or file. “For everyone” asks for your password.
system-remotes-none-user = No repositories are set up for you yet. Add one below.
system-remotes-none-system = No repositories are set up for everyone on this computer.
system-account-expired = Your Flathub session expired. Sign in again to use your bookmarks.
system-account-sign-out-failed = Signed out here, but Flathub could not be told: { $error }
system-account-bookmark-failed = Could not change the bookmark: { $error }
system-account-signed-in = Signed in to Flathub
system-account-signed-in-as = Signed in to Flathub · @{ $login }
system-account-sign-in = Sign in to Flathub
system-account-title = Flathub account
system-account-bookmarked-count = { $count ->
    [one] 1 bookmarked app
   *[other] { $count } bookmarked apps
}
system-account-bookmarks-loading = Loading your bookmarks…
system-account-bookmarks-failed = Your bookmarks could not be loaded: { $error }
system-account-sign-out = Sign out
system-account-open-bookmarks = Open bookmarks
system-account-bookmarks = Bookmarks
system-account-bookmarks-hint = They are the favorites of your flathub.org account, kept in sync. The session is stored in the system keyring (or a private file when there is none); Flathub ends it 24 hours after you sign in.
system-account-your-bookmarks = Your bookmarks
system-account-sign-in-hint = Bookmark apps and keep them in sync with flathub.org.
system-account-sign-in-with = Sign in with
system-account-sign-in-how = Your browser ends on a Flathub page that says “Login failed”. That is expected: Flathub only finishes sign-ins started on its own site. Copy the address of that page and come back here to finish.
system-account-unreachable = Couldn't reach Flathub.
system-account-providers-unavailable = Sign-in methods are not available right now.
system-account-providers-unavailable-hint = Check your connection, then try again.
system-account-no-providers = Flathub offers no sign-in methods right now.
system-account-no-providers-hint = Try again a little later.
system-account-continue = Continue
system-account-opens-browser = Opens your browser
system-account-contacting = Contacting Flathub for { $name }…
system-account-signing-in = Signing in…
system-account-open-browser = Open the browser
system-account-sign-in-failed = Sign-in didn't work.
system-account-step-1 = Your browser opened { $name }. Sign in there and allow Flathub access.
system-account-step-2 = The browser then lands on a flathub.org page that says “Login failed”. That is expected: don’t try again there, copy the page’s address from the address bar.
system-account-step-3 = Come back to this window: the sign-in finishes by itself. If it doesn’t, paste the address here.
system-account-finish = Finish sign-in
system-account-open-browser-again = Open the browser again
system-account-cancel = Cancel
system-account-finish-title = Finish signing in with { $name }
system-account-bookmarks-load-failed = Couldn't load your bookmarks.
system-account-apps-count = { $count ->
    [one] 1 app
   *[other] { $count } apps
}
system-account-refresh = Refresh bookmarks
system-account-no-bookmarks = No bookmarks yet.
system-account-no-bookmarks-hint = Bookmark an app from its page and it will wait here.
system-account-unavailable = Not available on Flathub
system-account-remove-bookmark = Remove bookmark
system-account-bookmarked = Bookmarked
system-account-bookmark = Bookmark
system-account-bookmark-remove-tip = Remove from your Flathub bookmarks
system-account-bookmark-add-tip = Add to your Flathub bookmarks
system-account-waiting = Waiting for Flathub
system-curated-empty = Nothing is curated here yet.
system-curated-empty-hint = Your distributor has not added any shelves to this page.
system-curated-read-failed = Couldn't read { $path }.
system-curated-title = Curated
system-curated-installing = Installing { $name }
system-curated-updating = Updating { $name }
system-curated-install-all = Install all
system-curated-show-more = Show { $count } more
system-curated-article-failed = This article couldn't be loaded.
## end system

## autostart: start at login
autostart-title = Start at login
autostart-hint = Start the app when you log in to your desktop
autostart-failed = Couldn't change whether { $name } starts at login: { $error }
## end autostart

## os: operating system updates
os-name-fallback = Operating system
os-class-sysext = System extension
os-class-confext = Configuration extension
os-class-portable = Portable service
os-class-machine = Virtual machine
os-class-component = Component
os-badge-running = Running
os-badge-installed = Installed
os-badge-downloaded = Downloaded
os-badge-available = Available
os-badge-protected = Protected
os-badge-obsolete = Obsolete
os-badge-incomplete = Incomplete
os-badge-interrupted = Interrupted
os-tag-restart = Restart needed
os-tag-repair = Needs repair
os-tag-retry = Retry download
os-running = Running { $version }
os-installed = Installed { $version }
os-versions = Versions
os-versions-empty = No versions found.
os-release-notes = Release notes
os-updates-sub = Operating system
os-components = Components
os-component-none = No separate components.
os-features = Optional features
os-features-pending = Changes are applied with the next update.
os-features-apply = Apply changes
os-feature-suggested = Suggested
os-feature-docs = Documentation
os-menu-home = Website
os-menu-support = Get support
os-menu-report = Report a problem
os-menu-vacuum = Remove old versions
os-menu-copy-version = Copy version
os-menu-repair = Repair
os-menu-install-version = Install this version
os-error-title = Couldn't read the system state
os-error-retry = Try again
os-offline-title = The system service isn't available
os-offline-body = Updates for the operating system can't be checked from here.
os-empty-title = Nothing to update
os-empty-hint = This system doesn't offer updates from here.
os-restart-lead = { $name } { $version } is installed.
os-restart-body = Restart to start using the new version.
os-restart-later = Later
os-restart-now = Restart now
os-restart-confirm-title = Restart the computer?
os-restart-confirm-body = Save your work first. The computer restarts right away.
os-shutdown-body = A firmware update needs the computer off: shut down, then turn it on again.
os-shutdown-now = Shut down now
os-shutdown-confirm-title = Shut down the computer?
os-shutdown-confirm-body = Save your work first. The computer shuts down right away; turn it on again to finish the update.
power-busy = Restarting and shutting down wait until firmware and system updates are installed.
os-strip-running = Running
os-strip-installed = Installed
os-strip-installed-restart = Installed, restart to use
os-strip-downloaded = Downloaded
os-strip-interrupted = Download interrupted
os-strip-up-to-date = Up to date
os-strip-unchecked = Not checked
os-strip-unchecked-sub = Needs an administrator
os-strip-offline = Unavailable
os-strip-available = Available
os-strip-checks = Update checks
os-strip-off = Off
os-strip-last = Checked { $when }
os-strip-next = At { $time } · checked { $last }
os-strip-next-only = At { $time }
os-day-today = Today
os-day-tomorrow = Tomorrow
os-day-yesterday = Yesterday
os-strip-versions = Versions
os-strip-protected = { $count ->
    [one] One protected
   *[other] { $count } protected
  }
os-when-today = today at { $time }
os-when-tomorrow = tomorrow at { $time }
os-when-yesterday = yesterday at { $time }
os-when-date = { $day } at { $time }
os-job-updating = Updating { $name } to { $version }
os-job-installing = Installing { $name } { $version }
os-job-repairing = Repairing { $name } { $version }
os-job-retrying = Downloading { $name } { $version } again
os-job-adopted-download = Downloading a system update started elsewhere
os-job-adopted-install = Installing a system update started elsewhere
os-job-adopted-vacuum = Freeing up space for system updates, started elsewhere
os-job-apply = Applying changes to { $name }
os-job-vacuum = Removing old versions of { $name }
os-job-feature-on = Turning on { $feature }
os-job-feature-off = Turning off { $feature }
os-job-component-updating = Updating { $name } to { $version }
os-notify-available = { $name } { $version } is available
os-notify-available-body = Open emporio to update.
os-notify-restart = { $name } is ready
os-notify-restart-body = Restart to start using the new version.
os-status-apps = { $count ->
    [one] One app update
   *[other] { $count } app updates
  }
os-status-available = { $name } { $version } is available
os-status-interrupted = { $name } { $version }: download interrupted
os-status-restart = { $name } { $version }: restart needed
os-status-none = Everything is up to date.
## end os

## ext: system and configuration extensions
ext-title = Extensions
ext-refresh = Refresh
ext-refreshing = Refreshing…
ext-busy-tip = Another change is in progress.
ext-empty = No extensions installed. Images for system extensions go in /var/lib/extensions, those for configuration extensions in /var/lib/confexts.
ext-version = Version { $version }
ext-source-sysupdate = Updated with the OS
ext-source-manual = Added manually
ext-source-system = Part of the system
ext-merged = Merged
ext-not-merged = Not merged
ext-disabled = Disabled
ext-error-title = Couldn't manage the extensions.
ext-error-tool = { $tool } failed: { $detail }
ext-error-denied = You aren't allowed to change the extensions.
ext-error-exists = Couldn't move { $name }: a file with that name is already there.
ext-error-failed = The change failed: { $detail }
ext-error-exit = The change failed (exit code { $code }).
ext-error-missing = { $tool } is not installed on this system.
## end ext

## firmware
fw-job-install = Updating { $name } to { $version }
fw-job-store-checksums = Storing checksums of { $name }
fw-job-verify = Verifying { $name }
fw-job-activate = Activating { $name }
fw-job-unlock = Unlocking { $name }
fw-job-clear = Clearing the last result of { $name }
fw-job-remote-on = Turning on { $name }
fw-job-remote-off = Turning off { $name }
fw-job-refresh = Checking for firmware updates
fw-file-no-devices = No device in this computer can use this file.
fw-notify-available = { $count ->
    [one] One firmware update is available
   *[other] { $count } firmware updates are available
  }
fw-status-updates = { $count ->
    [one] One firmware update
   *[other] { $count } firmware updates
  }
fw-restart-lead = Firmware was updated: { $names }.
fw-restart-body = Restart to finish installing it.
fw-shutdown-body = Shut down, then turn the computer on again to finish installing it.
fw-this-computer = This computer
fw-fwupd-version = fwupd { $version }
fw-checked = Checked { $when }
fw-never-checked = Never checked for updates
fw-check-now = Check now
fw-checking = Checking…
fw-retry = Try again
fw-back = Back to firmware
fw-busy = Something else is running on this device.
fw-empty-title = Firmware is not available
fw-empty-hint = The firmware service could not be read.
fw-error-title = Could not read the firmware of this computer
fw-refresh-failed = Could not download the firmware information
fw-battery-low = The battery is low
fw-battery-low-body = Plug in the computer to update firmware.
fw-no-metadata = No firmware information yet
fw-no-metadata-body = Check for updates to download what is available for your devices from the Linux Vendor Firmware Service.
fw-tab-devices = Devices
fw-tab-security = Security
fw-tab-history = History
fw-group-internal = In this computer
fw-group-external = Connected
fw-no-devices = No devices
fw-no-devices-hint = fwupd does not manage any device on this computer.
fw-tag-reboot = Needs restart
fw-tag-shutdown = Needs shutdown
fw-tag-ac = Needs AC power
fw-tag-locked = Locked
fw-tag-fde = Disk encryption
fw-tag-emulated = Emulated
fw-tag-eol = End of life
fw-tag-problem = Not ready
fw-tag-failed = Last update failed
fw-state-pending = Waiting for a restart
fw-state-success = Updated
fw-state-failed = Failed
fw-state-needs-reboot = Restart needed
fw-hsi-badge = Security HSI:{ $level }
fw-hsi-issue = Runtime issue
fw-hsi-title = Host Security ID: HSI:{ $level }
fw-hsi-0 = Some of the most basic security checks of the firmware failed.
fw-hsi-1 = The basic security checks of the firmware pass.
fw-hsi-2 = The important security checks of the firmware pass.
fw-hsi-3 = The extended security checks of the firmware pass.
fw-hsi-4 = The strictest security checks of the firmware pass.
fw-hsi-runtime-updates = Firmware updates are installed from a trusted source.
fw-hsi-runtime-attestation = The firmware is checked while the computer runs.
fw-hsi-runtime-issue = A problem was found while the computer runs.
fw-level-1 = Level 1: basic protection
fw-level-2 = Level 2: important protection
fw-level-3 = Level 3: extended protection
fw-level-4 = Level 4: system protection
fw-level-runtime = While running
fw-level-passed = { $passed } of { $total } checks pass
fw-sec-pass = Pass
fw-sec-fail = Fail
fw-sec-unknown = Unknown
fw-learn-more = Learn more
fw-security-empty = No security information
fw-security-empty-hint = The firmware of this computer does not report security attributes.
fw-events = Recent changes
fw-events-hint = What changed in the security of the firmware since the last time.
fw-result-enabled = Enabled
fw-result-not-enabled = Not enabled
fw-result-valid = Valid
fw-result-not-valid = Not valid
fw-result-locked = Locked
fw-result-not-locked = Not locked
fw-result-encrypted = Encrypted
fw-result-not-encrypted = Not encrypted
fw-result-tainted = Tainted
fw-result-not-tainted = Not tainted
fw-result-found = Found
fw-result-not-found = Not found
fw-result-supported = Supported
fw-result-not-supported = Not supported
fw-history = Past updates
fw-history-empty = No firmware updates yet
fw-history-empty-hint = Updates installed on this computer will appear here.
fw-device-gone = This device is gone
fw-device-gone-hint = It may have been unplugged.
fw-releases-failed = Could not read the versions of this device
fw-locked = This device is locked
fw-locked-body = Unlock it to update its firmware.
fw-unlock = Unlock
fw-needs-activation = The update is installed but not active
fw-needs-activation-body = Activate it to start using the new firmware.
fw-activate = Activate
fw-cannot-update = This device cannot be updated now
fw-update-failed = The update was not installed:
fw-menu-verify = Verify firmware
fw-menu-store-checksums = Store checksums
fw-menu-clear-results = Clear the last result
fw-menu-copy-id = Copy device ID
fw-details = Details
fw-detail-serial = Serial number
fw-detail-protocol = Protocol
fw-detail-branch = Branch
fw-detail-duration = Update takes
fw-detail-id = Device ID
fw-detail-guids = Identifiers
fw-detail-guids-count = { $count ->
    [one] One identifier
   *[other] { $count } identifiers
  }
fw-duration-seconds = { $count ->
    [one] About one second
   *[other] About { $count } seconds
  }
fw-duration-minutes = { $count ->
    [one] About one minute
   *[other] About { $count } minutes
  }
fw-strip-version = Version
fw-strip-lowest = Lowest allowed
fw-strip-bootloader = Bootloader
fw-strip-vendor = Vendor
fw-strip-plugin = Plugin
fw-last-update = Last update
fw-releases = Versions
fw-releases-empty = No other versions
fw-releases-empty-hint = No firmware is on offer for this device.
fw-show-all = { $count ->
    [one] Show the version
   *[other] Show all { $count } versions
  }
fw-show-fewer = Show fewer
fw-install-version = Install this version
fw-not-updatable = This device cannot be updated.
fw-release-installed = Installed
fw-release-newer = Newer
fw-release-older = Older
fw-release-trusted = Trusted
fw-release-untrusted = Not signed
fw-release-community = Community
fw-release-blocked = Blocked
fw-release-fixes = Fixes:
fw-urgency-medium = Medium urgency
fw-urgency-high = High urgency
fw-urgency-critical = Critical urgency
fw-kind-update = Update
fw-kind-downgrade = Downgrade
fw-kind-reinstall = Reinstall
fw-confirm-update = Update { $name } to { $version }?
fw-confirm-downgrade = Install an older version on { $name }?
fw-confirm-downgrade-body = This replaces { $version } with an older version. Some fixes of the newer one will be lost.
fw-confirm-reinstall = Install { $version } on { $name } again?
fw-confirm-reinstall-body = This version is already installed.
fw-confirm-community = This firmware comes from the community, not from the manufacturer.
fw-confirm-fde = Updating can change what unlocks your encrypted disk. Have your recovery key ready.
fw-confirm-ac = The computer must be plugged in.
fw-confirm-reboot = The computer restarts to finish the update.
fw-confirm-shutdown = The computer shuts down to finish the update.
fw-confirm-all-title = Install { $count } firmware updates?
fw-confirm-all-body = These updates ask for your confirmation first. The others are already queued.
fw-confirm-all-item = { $name }: { $version }
fw-confirm-all-go = Install all
fw-request-ok = Done
fw-agreement-title = Turn on { $name }?
fw-agreement-agree = Agree and turn on
fw-file-title = Install firmware from a file
fw-file-body = { $file } can update these devices:
fw-file-install = Install
fw-file-failed = This file cannot be used
fw-file-close = Close
fw-remotes-title = Firmware
fw-remotes-note = Where fwupd looks for firmware updates.
fw-remote-refreshed = refreshed { $when }
fw-remote-never = never refreshed
fw-remote-local = on this computer
fw-updates-sub = Firmware
fw-updates-sub-vendor = Firmware · { $vendor }
shell-nav-firmware = Firmware
lists-verb-verified = Verified
lists-verb-verifying = Verifying
lists-verb-refreshed = Checked
lists-verb-refreshing = Checking
## end firmware

## reviews: ratings and reviews from ODRS
reviews-title = Reviews
reviews-strip-label = Rating
reviews-count = { $count ->
    [one] { $count } review
   *[other] { $count } reviews
}
reviews-sort-helpful = Most helpful
reviews-sort-newest = Newest
reviews-none = No reviews yet. Be the first to write one.
reviews-source = Ratings and reviews come from the Open Desktop Ratings Service (odrs.gnome.org), shared with GNOME Software.
reviews-by = by { $author }
reviews-version = version { $version }
reviews-helpful = Helpful
reviews-not-helpful = Not helpful
reviews-report = Report
reviews-remove = Remove
reviews-yours = Your review
reviews-voted = You already voted on this review
reviews-working = Please wait…
reviews-show-all = Show all { $count } reviews
reviews-show-fewer = Show fewer
reviews-failed = The service refused this: { $detail }
reviews-write = Write a review
reviews-dialog-title = Review { $name }
reviews-dialog-rating = Rating
reviews-dialog-name = Name
reviews-dialog-name-placeholder = Shown with your review
reviews-dialog-summary = Summary
reviews-dialog-summary-placeholder = A few words
reviews-dialog-text = Review
reviews-dialog-text-placeholder = What do you think of this app?
reviews-dialog-note = Your review is public. It is shown with this name, your language, your distribution and the app’s version.
reviews-send = Send review
reviews-sending = Sending…
reviews-problem-stars = Choose from 1 to 5 stars.
reviews-problem-name = Enter a name.
reviews-problem-short = The summary and the review need at least { $min } characters each.
reviews-problem-long = The summary can have up to { $summary } characters and the review up to { $text }.
reviews-problem-markup = The summary and the review cannot contain “<”.
## end reviews

## settings: the user's own settings and the about section
shell-nav-settings = Settings
settings-title = Settings
settings-save-failed = Your settings could not be saved: { $error }
settings-appearance-title = Appearance
settings-style = Style
settings-style-hint = Light or dark colours
settings-style-system = Follow system
settings-style-light = Light
settings-style-dark = Dark
settings-text-size = Text size
settings-text-size-hint = Ctrl+Plus and Ctrl+Minus change it from anywhere
settings-text-follow = Follow system ({ $percent }%)
settings-language-title = Language
settings-language = Language
settings-language-hint = Menus, buttons and messages
settings-language-follow = Follow system
settings-language-note = App descriptions come from the catalog and keep following the system language.
settings-background-title = Background
settings-background = Run in the background
settings-background-hint = Keep checking for updates after the window is closed
settings-keyboard-title = Keyboard
settings-shortcuts = Keyboard shortcuts
settings-shortcuts-hint = See every shortcut
settings-shortcuts-show = Show
settings-about-title = About emporio
settings-about-tagline = A software center for Flatpak apps, OS and firmware updates
settings-about-version = Version { $version }
settings-about-author = Author
settings-about-license = License
settings-about-translations = Translations
settings-about-website = Website
settings-about-report = Report a problem
## end settings
