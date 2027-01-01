//! Interface translations for the main OxidBit window.
//!
//! The English key is the source string. `tr(LanguageUi::English, key)`
//! returns the key unchanged, so tests and logs stay stable in English.
//! Untranslated strings fall back to the English key.

/// Interface language selected in Settings.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum LanguageUi {
    #[default]
    English,
    German,
    Spanish,
    French,
}

impl LanguageUi {
    pub const ALL: [LanguageUi; 4] = [
        LanguageUi::English,
        LanguageUi::German,
        LanguageUi::Spanish,
        LanguageUi::French,
    ];

    /// Name of the language in its own language.
    pub fn native_name(self) -> &'static str {
        match self {
            Self::English => "English",
            Self::German => "Deutsch",
            Self::Spanish => "Español",
            Self::French => "Français",
        }
    }

    pub fn tag(self) -> &'static str {
        match self {
            Self::English => "en",
            Self::German => "de",
            Self::Spanish => "es",
            Self::French => "fr",
        }
    }
}

/// Translate an English interface string into `lang`.
pub fn tr(lang: LanguageUi, key: &'static str) -> &'static str {
    match lang {
        LanguageUi::English => key,
        LanguageUi::German => german(key).unwrap_or(key),
        LanguageUi::Spanish => spanish(key).unwrap_or(key),
        LanguageUi::French => french(key).unwrap_or(key),
    }
}

fn german(key: &str) -> Option<&'static str> {
    Some(match key {
        "Transfers" => "Übertragungen",
        "Statistics" => "Statistik",
        "Trackers" => "Tracker",
        "Settings" => "Einstellungen",
        "Add" => "Hinzufügen",
        "Add torrent or magnet link" => "Torrent oder Magnet-Link hinzufügen",
        "Search" => "Suche",
        "Filters" => "Filter",
        "All" => "Alle",
        "Downloading" => "Wird heruntergeladen",
        "Seeding" => "Wird geteilt",
        "Paused" => "Pausiert",
        "Completed" => "Abgeschlossen",
        "Queued" => "In Warteschlange",
        "Metadata" => "Metadaten",
        "Initializing" => "Wird vorbereitet",
        "Active" => "Aktiv",
        "Inactive" => "Inaktiv",
        "Error" => "Fehler",
        "Uncategorized" => "Ohne Kategorie",
        "Software / ISOs" => "Software / ISOs",
        "Media" => "Medien",
        "Games" => "Spiele",
        "Columns" => "Spalten",
        "Name" => "Name",
        "Size" => "Größe",
        "Progress" => "Fortschritt",
        "Status" => "Status",
        "Down" => "Runter",
        "Up" => "Hoch",
        "Seeds" => "Seeds",
        "Peers" => "Peers",
        "Peers / Seeds" => "Peers / Seeds",
        "ETA" => "Restzeit",
        "Ratio" => "Verhältnis",
        "Health" => "Zustand",
        "Save Path" => "Speicherort",
        "Added" => "Hinzugefügt",
        "Piece Size" => "Teilgröße",
        "Info Hash" => "Info-Hash",
        "Total Size" => "Gesamtgröße",
        "Downloaded" => "Heruntergeladen",
        "Uploaded" => "Hochgeladen",
        "Remaining" => "Verbleibend",
        "Share Ratio" => "Verhältnis",
        "Sequential Download" => "Sequenzieller Download",
        "Sequential: On" => "Sequenziell: Ein",
        "Sequential: Off" => "Sequenziell: Aus",
        "Sequential" => "Sequenziell",
        "Label" => "Bezeichnung",
        "Set Label…" => "Bezeichnung festlegen…",
        "Set label" => "Bezeichnung festlegen",
        "No label" => "Keine Bezeichnung",
        "Resume" => "Fortsetzen",
        "Pause" => "Pausieren",
        "Resume All" => "Alle fortsetzen",
        "Pause All" => "Alle pausieren",
        "Clear Finished" => "Abgeschlossene entfernen",
        "Remove" => "Entfernen",
        "Remove Torrent" => "Torrent entfernen",
        "Remove Torrent and Files" => "Torrent und Dateien entfernen",
        "Remove torrent?" => "Torrent entfernen?",
        "Remove selected torrents?" => "Ausgewählte Torrents entfernen?",
        "Open Folder" => "Ordner öffnen",
        "Copy Magnet Link" => "Magnet-Link kopieren",
        "Copy Info Hash" => "Info-Hash kopieren",
        "Reannounce Trackers" => "Tracker erneut ankündigen",
        "Details" => "Details",
        "General" => "Allgemein",
        "Files" => "Dateien",
        "Pieces" => "Teile",
        "Torrent not found" => "Torrent nicht gefunden",
        "No torrents yet" => "Noch keine Torrents",
        "Add a torrent or magnet link to start downloading." => {
            "Füge einen Torrent oder Magnet-Link hinzu, um den Download zu starten."
        }
        "Save" => "Speichern",
        "Cancel" => "Abbrechen",
        "Close" => "Schließen",
        "Apply" => "Übernehmen",
        "Reset" => "Zurücksetzen",
        "Unsaved changes" => "Ungespeicherte Änderungen",
        "Downloads" => "Downloads",
        "Connection" => "Verbindung",
        "Automation" => "Automatisierung",
        "Completion" => "Abschluss",
        "Privacy" => "Datenschutz",
        "Window and tray" => "Fenster und Taskleiste",
        "Windows integration" => "Windows-Integration",
        "Language" => "Sprache",
        "Logs and history" => "Protokolle und Verlauf",
        "About" => "Über",
        "Peer exchange (PEX)" => "Peer-Austausch (PEX)",
        "Allow peers to share peer addresses (BEP 11)." => {
            "Peers dürfen Peer-Adressen austauschen (BEP 11)."
        }
        "Move completed downloads" => "Abgeschlossene Downloads verschieben",
        "Move folder" => "Zielordner",
        "Extract completed archives" => "Abgeschlossene Archive entpacken",
        "Extract .zip, .tar, .tar.gz and .gz archives next to the data." => {
            "Entpackt .zip-, .tar-, .tar.gz- und .gz-Archive neben die Daten."
        }
        "Open logs folder" => "Protokollordner öffnen",
        "Clear logs" => "Protokolle löschen",
        "Clear speed history" => "Geschwindigkeitsverlauf löschen",
        "Interface language. Applies immediately." => "Sprache der Oberfläche. Gilt sofort.",
        "Show OxidBit" => "OxidBit anzeigen",
        "Pause all" => "Alle pausieren",
        "Resume all" => "Alle fortsetzen",
        "Open download folder" => "Downloadordner öffnen",
        "Exit OxidBit" => "OxidBit beenden",
        "Download complete" => "Download abgeschlossen",
        "finished" => "fertig",
        "VPN gate closed. The torrent engine stopped." => {
            "VPN-Sperre geschlossen. Die Torrent-Engine wurde beendet."
        }
        "Quit" => "Beenden",
        "Filter torrents" => "Torrents filtern",
        "Filter by label" => "Nach Bezeichnung filtern",
        "Clear search" => "Suche löschen",
        "Drop .torrent files or magnet links here" => {
            ".torrent-Dateien oder Magnet-Links hier ablegen"
        }
        "Refresh" => "Aktualisieren",
        "Skip" => "Überspringen",
        "Dismiss" => "Schließen",
        "Edit" => "Bearbeiten",
        "Copy" => "Kopieren",
        "All Torrents" => "Alle Torrents",
        "Stalled / Error" => "Blockiert / Fehler",
        "Down Speed" => "Geschw. runter",
        "Up Speed" => "Geschw. hoch",
        "Enabled" => "Aktiviert",
        "Disabled" => "Deaktiviert",
        "Add Magnet / Torrent" => "Magnet / Torrent hinzufügen",
        "Clear filters" => "Filter zurücksetzen",
        "No torrents match this view" => "Keine Torrents in dieser Ansicht",
        "Try another status, category, or search term." => {
            "Versuche einen anderen Status, eine andere Kategorie oder einen anderen Suchbegriff."
        }
        "Speed Graph" => "Geschwindigkeit",
        "Torrent Health column" => "Spalte Torrent-Zustand",
        "Jump to view, category..." => "Zu Ansicht, Kategorie springen…",
        "Drop Magnet / .torrent" => "Magnet / .torrent ablegen",
        "SMART VIEWS" => "SCHNELLANSICHTEN",
        "WORKSPACES & DISK" => "ARBEITSBEREICHE & DATENTRÄGER",
        "TRACKER HEALTH" => "TRACKER-ZUSTAND",
        "LIVE" => "LIVE",
        "VPN Gate" => "VPN-Sperre",
        "PeerBlocker" => "Peer-Filter",
        "Save Changes" => "Änderungen speichern",
        "All changes saved" => "Alle Änderungen gespeichert",
        "Network privacy" => "Netzwerk-Datenschutz",
        "Interface language" => "Sprache der Oberfläche",
        "Applies after saving settings." => "Gilt nach dem Speichern der Einstellungen.",
        "Logs are stored locally in the OxidBit config folder." => {
            "Protokolle werden lokal im OxidBit-Konfigurationsordner gespeichert."
        }
        "Browse" => "Durchsuchen",
        _ => return None,
    })
}

fn spanish(key: &str) -> Option<&'static str> {
    Some(match key {
        "Transfers" => "Transferencias",
        "Statistics" => "Estadísticas",
        "Trackers" => "Rastreadores",
        "Settings" => "Ajustes",
        "Add" => "Añadir",
        "Add torrent or magnet link" => "Añadir torrent o enlace magnet",
        "Search" => "Buscar",
        "Filters" => "Filtros",
        "All" => "Todos",
        "Downloading" => "Descargando",
        "Seeding" => "Compartiendo",
        "Paused" => "Pausado",
        "Completed" => "Completado",
        "Queued" => "En cola",
        "Metadata" => "Metadatos",
        "Initializing" => "Inicializando",
        "Active" => "Activos",
        "Inactive" => "Inactivos",
        "Error" => "Error",
        "Uncategorized" => "Sin categoría",
        "Software / ISOs" => "Software / ISO",
        "Media" => "Multimedia",
        "Games" => "Juegos",
        "Columns" => "Columnas",
        "Name" => "Nombre",
        "Size" => "Tamaño",
        "Progress" => "Progreso",
        "Status" => "Estado",
        "Down" => "Bajada",
        "Up" => "Subida",
        "Seeds" => "Semillas",
        "Peers" => "Pares",
        "Peers / Seeds" => "Pares / Semillas",
        "ETA" => "Tiempo restante",
        "Ratio" => "Proporción",
        "Health" => "Salud",
        "Save Path" => "Ruta de guardado",
        "Added" => "Añadido",
        "Piece Size" => "Tamaño de pieza",
        "Info Hash" => "Hash de información",
        "Total Size" => "Tamaño total",
        "Downloaded" => "Descargado",
        "Uploaded" => "Subido",
        "Remaining" => "Restante",
        "Share Ratio" => "Proporción",
        "Sequential Download" => "Descarga secuencial",
        "Sequential: On" => "Secuencial: sí",
        "Sequential: Off" => "Secuencial: no",
        "Sequential" => "Secuencial",
        "Label" => "Etiqueta",
        "Set Label…" => "Establecer etiqueta…",
        "Set label" => "Establecer etiqueta",
        "No label" => "Sin etiqueta",
        "Resume" => "Reanudar",
        "Pause" => "Pausar",
        "Resume All" => "Reanudar todo",
        "Pause All" => "Pausar todo",
        "Clear Finished" => "Quitar completados",
        "Remove" => "Eliminar",
        "Remove Torrent" => "Eliminar torrent",
        "Remove Torrent and Files" => "Eliminar torrent y archivos",
        "Remove torrent?" => "¿Eliminar torrent?",
        "Remove selected torrents?" => "¿Eliminar los torrents seleccionados?",
        "Open Folder" => "Abrir carpeta",
        "Copy Magnet Link" => "Copiar enlace magnet",
        "Copy Info Hash" => "Copiar hash de información",
        "Reannounce Trackers" => "Reanunciar rastreadores",
        "Details" => "Detalles",
        "General" => "General",
        "Files" => "Archivos",
        "Pieces" => "Piezas",
        "Torrent not found" => "Torrent no encontrado",
        "No torrents yet" => "Aún no hay torrents",
        "Add a torrent or magnet link to start downloading." => {
            "Añade un torrent o enlace magnet para empezar a descargar."
        }
        "Save" => "Guardar",
        "Cancel" => "Cancelar",
        "Close" => "Cerrar",
        "Apply" => "Aplicar",
        "Reset" => "Restablecer",
        "Unsaved changes" => "Cambios sin guardar",
        "Downloads" => "Descargas",
        "Connection" => "Conexión",
        "Automation" => "Automatización",
        "Completion" => "Finalización",
        "Privacy" => "Privacidad",
        "Window and tray" => "Ventana y bandeja",
        "Windows integration" => "Integración con Windows",
        "Language" => "Idioma",
        "Logs and history" => "Registros e historial",
        "About" => "Acerca de",
        "Peer exchange (PEX)" => "Intercambio de pares (PEX)",
        "Allow peers to share peer addresses (BEP 11)." => {
            "Permite que los pares compartan direcciones (BEP 11)."
        }
        "Move completed downloads" => "Mover descargas completadas",
        "Move folder" => "Carpeta de destino",
        "Extract completed archives" => "Extraer archivos completados",
        "Extract .zip, .tar, .tar.gz and .gz archives next to the data." => {
            "Extrae archivos .zip, .tar, .tar.gz y .gz junto a los datos."
        }
        "Open logs folder" => "Abrir carpeta de registros",
        "Clear logs" => "Borrar registros",
        "Clear speed history" => "Borrar historial de velocidad",
        "Interface language. Applies immediately." => {
            "Idioma de la interfaz. Se aplica de inmediato."
        }
        "Show OxidBit" => "Mostrar OxidBit",
        "Pause all" => "Pausar todo",
        "Resume all" => "Reanudar todo",
        "Open download folder" => "Abrir carpeta de descargas",
        "Exit OxidBit" => "Salir de OxidBit",
        "Download complete" => "Descarga completada",
        "finished" => "terminado",
        "VPN gate closed. The torrent engine stopped." => {
            "Puerta VPN cerrada. El motor de torrents se detuvo."
        }
        "Quit" => "Salir",
        "Filter torrents" => "Filtrar torrents",
        "Filter by label" => "Filtrar por etiqueta",
        "Clear search" => "Borrar búsqueda",
        "Drop .torrent files or magnet links here" => {
            "Suelta archivos .torrent o enlaces magnet aquí"
        }
        "Refresh" => "Actualizar",
        "Skip" => "Omitir",
        "Dismiss" => "Descartar",
        "Edit" => "Editar",
        "Copy" => "Copiar",
        "All Torrents" => "Todos los torrents",
        "Stalled / Error" => "Bloqueado / Error",
        "Down Speed" => "Velocidad bajada",
        "Up Speed" => "Velocidad subida",
        "Enabled" => "Activado",
        "Disabled" => "Desactivado",
        "Add Magnet / Torrent" => "Añadir magnet / torrent",
        "Clear filters" => "Borrar filtros",
        "No torrents match this view" => "Ningún torrent coincide con esta vista",
        "Try another status, category, or search term." => {
            "Prueba otro estado, categoría o término de búsqueda."
        }
        "Speed Graph" => "Velocidad",
        "Torrent Health column" => "Columna Estado del torrent",
        "Jump to view, category..." => "Ir a vista, categoría…",
        "Drop Magnet / .torrent" => "Soltar magnet / .torrent",
        "SMART VIEWS" => "VISTAS INTELIGENTES",
        "WORKSPACES & DISK" => "ÁREAS DE TRABAJO Y DISCO",
        "TRACKER HEALTH" => "ESTADO DE RASTREADORES",
        "LIVE" => "EN VIVO",
        "VPN Gate" => "Puerta VPN",
        "PeerBlocker" => "Bloqueador de pares",
        "Save Changes" => "Guardar cambios",
        "All changes saved" => "Todos los cambios guardados",
        "Network privacy" => "Privacidad de red",
        "Interface language" => "Idioma de la interfaz",
        "Applies after saving settings." => "Se aplica al guardar los ajustes.",
        "Logs are stored locally in the OxidBit config folder." => {
            "Los registros se guardan localmente en la carpeta de configuración de OxidBit."
        }
        "Browse" => "Examinar",
        _ => return None,
    })
}

fn french(key: &str) -> Option<&'static str> {
    Some(match key {
        "Transfers" => "Transferts",
        "Statistics" => "Statistiques",
        "Trackers" => "Traqueurs",
        "Settings" => "Paramètres",
        "Add" => "Ajouter",
        "Add torrent or magnet link" => "Ajouter un torrent ou un lien magnet",
        "Search" => "Rechercher",
        "Filters" => "Filtres",
        "All" => "Tous",
        "Downloading" => "Téléchargement",
        "Seeding" => "Partage",
        "Paused" => "En pause",
        "Completed" => "Terminé",
        "Queued" => "En attente",
        "Metadata" => "Métadonnées",
        "Initializing" => "Initialisation",
        "Active" => "Actifs",
        "Inactive" => "Inactifs",
        "Error" => "Erreur",
        "Uncategorized" => "Sans catégorie",
        "Software / ISOs" => "Logiciels / ISO",
        "Media" => "Médias",
        "Games" => "Jeux",
        "Columns" => "Colonnes",
        "Name" => "Nom",
        "Size" => "Taille",
        "Progress" => "Progression",
        "Status" => "État",
        "Down" => "Descendant",
        "Up" => "Montant",
        "Seeds" => "Sources",
        "Peers" => "Pairs",
        "Peers / Seeds" => "Pairs / Sources",
        "ETA" => "Temps restant",
        "Ratio" => "Ratio",
        "Health" => "Santé",
        "Save Path" => "Dossier de destination",
        "Added" => "Ajouté",
        "Piece Size" => "Taille des morceaux",
        "Info Hash" => "Hash d'information",
        "Total Size" => "Taille totale",
        "Downloaded" => "Téléchargé",
        "Uploaded" => "Envoyé",
        "Remaining" => "Restant",
        "Share Ratio" => "Ratio de partage",
        "Sequential Download" => "Téléchargement séquentiel",
        "Sequential: On" => "Séquentiel : oui",
        "Sequential: Off" => "Séquentiel : non",
        "Sequential" => "Séquentiel",
        "Label" => "Étiquette",
        "Set Label…" => "Définir l'étiquette…",
        "Set label" => "Définir l'étiquette",
        "No label" => "Aucune étiquette",
        "Resume" => "Reprendre",
        "Pause" => "Pause",
        "Resume All" => "Tout reprendre",
        "Pause All" => "Tout mettre en pause",
        "Clear Finished" => "Retirer les terminés",
        "Remove" => "Supprimer",
        "Remove Torrent" => "Supprimer le torrent",
        "Remove Torrent and Files" => "Supprimer le torrent et les fichiers",
        "Remove torrent?" => "Supprimer le torrent ?",
        "Remove selected torrents?" => "Supprimer les torrents sélectionnés ?",
        "Open Folder" => "Ouvrir le dossier",
        "Copy Magnet Link" => "Copier le lien magnet",
        "Copy Info Hash" => "Copier le hash d'information",
        "Reannounce Trackers" => "Réannoncer les traqueurs",
        "Details" => "Détails",
        "General" => "Général",
        "Files" => "Fichiers",
        "Pieces" => "Morceaux",
        "Torrent not found" => "Torrent introuvable",
        "No torrents yet" => "Aucun torrent pour l'instant",
        "Add a torrent or magnet link to start downloading." => {
            "Ajoutez un torrent ou un lien magnet pour commencer le téléchargement."
        }
        "Save" => "Enregistrer",
        "Cancel" => "Annuler",
        "Close" => "Fermer",
        "Apply" => "Appliquer",
        "Reset" => "Réinitialiser",
        "Unsaved changes" => "Modifications non enregistrées",
        "Downloads" => "Téléchargements",
        "Connection" => "Connexion",
        "Automation" => "Automatisation",
        "Completion" => "Fin de téléchargement",
        "Privacy" => "Confidentialité",
        "Window and tray" => "Fenêtre et zone de notification",
        "Windows integration" => "Intégration Windows",
        "Language" => "Langue",
        "Logs and history" => "Journaux et historique",
        "About" => "À propos",
        "Peer exchange (PEX)" => "Échange de pairs (PEX)",
        "Allow peers to share peer addresses (BEP 11)." => {
            "Autorise les pairs à partager leurs adresses (BEP 11)."
        }
        "Move completed downloads" => "Déplacer les téléchargements terminés",
        "Move folder" => "Dossier de destination",
        "Extract completed archives" => "Extraire les archives terminées",
        "Extract .zip, .tar, .tar.gz and .gz archives next to the data." => {
            "Extrait les archives .zip, .tar, .tar.gz et .gz à côté des données."
        }
        "Open logs folder" => "Ouvrir le dossier des journaux",
        "Clear logs" => "Effacer les journaux",
        "Clear speed history" => "Effacer l'historique de vitesse",
        "Interface language. Applies immediately." => {
            "Langue de l'interface. Appliquée immédiatement."
        }
        "Show OxidBit" => "Afficher OxidBit",
        "Pause all" => "Tout mettre en pause",
        "Resume all" => "Tout reprendre",
        "Open download folder" => "Ouvrir le dossier de téléchargement",
        "Exit OxidBit" => "Quitter OxidBit",
        "Download complete" => "Téléchargement terminé",
        "finished" => "terminé",
        "VPN gate closed. The torrent engine stopped." => {
            "Verrou VPN fermé. Le moteur de torrents s'est arrêté."
        }
        "Quit" => "Quitter",
        "Filter torrents" => "Filtrer les torrents",
        "Filter by label" => "Filtrer par étiquette",
        "Clear search" => "Effacer la recherche",
        "Drop .torrent files or magnet links here" => {
            "Déposez des fichiers .torrent ou des liens magnet ici"
        }
        "Refresh" => "Actualiser",
        "Skip" => "Passer",
        "Dismiss" => "Ignorer",
        "Edit" => "Modifier",
        "Copy" => "Copier",
        "All Torrents" => "Tous les torrents",
        "Stalled / Error" => "Bloqué / Erreur",
        "Down Speed" => "Vitesse descendante",
        "Up Speed" => "Vitesse montante",
        "Enabled" => "Activé",
        "Disabled" => "Désactivé",
        "Add Magnet / Torrent" => "Ajouter magnet / torrent",
        "Clear filters" => "Effacer les filtres",
        "No torrents match this view" => "Aucun torrent ne correspond à cette vue",
        "Try another status, category, or search term." => {
            "Essayez un autre état, une autre catégorie ou un autre terme de recherche."
        }
        "Speed Graph" => "Vitesse",
        "Torrent Health column" => "Colonne Santé du torrent",
        "Jump to view, category..." => "Aller à la vue, catégorie…",
        "Drop Magnet / .torrent" => "Déposer magnet / .torrent",
        "SMART VIEWS" => "VUES INTELLIGENTES",
        "WORKSPACES & DISK" => "ESPACES DE TRAVAIL ET DISQUE",
        "TRACKER HEALTH" => "SANTÉ DES TRAQUEURS",
        "LIVE" => "DIRECT",
        "VPN Gate" => "Verrou VPN",
        "PeerBlocker" => "Bloqueur de pairs",
        "Save Changes" => "Enregistrer les modifications",
        "All changes saved" => "Toutes les modifications sont enregistrées",
        "Network privacy" => "Confidentialité réseau",
        "Interface language" => "Langue de l'interface",
        "Applies after saving settings." => "S'applique après l'enregistrement des paramètres.",
        "Logs are stored locally in the OxidBit config folder." => {
            "Les journaux sont enregistrés localement dans le dossier de configuration d'OxidBit."
        }
        "Browse" => "Parcourir",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn english_returns_keys_and_other_languages_translate() {
        assert_eq!(tr(LanguageUi::English, "Settings"), "Settings");
        assert_eq!(tr(LanguageUi::German, "Settings"), "Einstellungen");
        assert_eq!(tr(LanguageUi::Spanish, "Settings"), "Ajustes");
        assert_eq!(tr(LanguageUi::French, "Settings"), "Paramètres");
        assert_eq!(tr(LanguageUi::German, "Untranslated key"), "Untranslated key");
        assert_eq!(LanguageUi::ALL.len(), 4);
        assert_eq!(LanguageUi::German.native_name(), "Deutsch");
    }
}
