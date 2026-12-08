//! Interface languages. German is the source text; the table holds English, Spanish, French and
//! Chinese. A key may carry a `#hint` when one German word needs two translations ("Titel" as
//! the Songs page vs. the title column); German shows the part before `#`.

use std::cell::Cell;

/// Language codes in table column order (0 = German, the keys themselves).
pub const CODES: [&str; 5] = ["de", "en", "es", "fr", "zh"];

// The UI thread sets and reads it; tests run on their own threads and don't disturb each other.
thread_local! {
    static LANG: Cell<usize> = const { Cell::new(0) };
}

/// `code` is one of CODES or "system" (the Windows display language).
pub fn set_language(code: &str) {
    let code = if code == "system" { system() } else { code };
    LANG.set(CODES.iter().position(|c| *c == code).unwrap_or(0));
}

/// The Windows display language when the app has it, else English.
pub fn system() -> &'static str {
    // Primary language id of the user's UI language (low 10 bits of the LANGID).
    match unsafe { windows::Win32::Globalization::GetUserDefaultUILanguage() } & 0x3ff {
        0x07 => "de",
        0x0a => "es",
        0x0c => "fr",
        0x04 => "zh",
        _ => "en",
    }
}

/// Code of the language shown now ("de", "en", …).
pub fn code() -> &'static str {
    CODES[lang()]
}

pub fn lang() -> usize {
    LANG.get()
}

/// The current language's text for a German key (the key itself if there's no translation).
pub fn tr(de: &'static str) -> &'static str {
    let base = de.split('#').next().unwrap_or(de);
    match lang() {
        0 => base,
        l => TABLE.iter().find(|(k, _)| *k == de).map_or(base, |(_, tr)| tr[l - 1]),
    }
}

/// `tr` for text that isn't a literal (shelf titles we built ourselves, e.g. search results).
pub fn trs(de: &str) -> String {
    match lang() {
        0 => de.to_string(),
        l => TABLE.iter().find(|(k, _)| *k == de).map_or_else(|| de.to_string(), |(_, tr)| tr[l - 1].to_string()),
    }
}

/// An equalizer preset's name (stored by its German name) in the current language. Its own
/// `#eq` keys: "Sprache" is also the settings' "Language".
pub fn preset(de: &str) -> String {
    let key = format!("{de}#eq");
    match lang() {
        0 => de.to_string(),
        l => TABLE.iter().find(|(k, _)| *k == key).map_or_else(|| de.to_string(), |(_, tr)| tr[l - 1].to_string()),
    }
}

/// `tr` for a template with one `{}`.
pub fn trf(de: &'static str, arg: &str) -> String {
    tr(de).replacen("{}", arg, 1)
}

/// A date in the current language: "21. Februar 2025", "21 February 2025", "2025年2月21日".
pub fn date(y: i64, m: i64, d: i64, short: bool) -> String {
    let i = (m.clamp(1, 12) - 1) as usize;
    match lang() {
        1 => format!("{d} {} {y}", if short { &EN[i][..3] } else { EN[i] }),
        2 => format!("{d} {} {y}", if short { &ES[i][..3] } else { ES[i] }),
        3 => format!("{d} {} {y}", if short { FR_SHORT[i] } else { FR[i] }),
        4 => format!("{y}年{m}月{d}日"),
        _ => format!("{d}. {} {y}", if short { DE_SHORT[i] } else { DE[i] }),
    }
}

const DE: [&str; 12] = ["Januar", "Februar", "März", "April", "Mai", "Juni", "Juli", "August", "September", "Oktober", "November", "Dezember"];
const DE_SHORT: [&str; 12] = ["Jan.", "Feb.", "März", "Apr.", "Mai", "Juni", "Juli", "Aug.", "Sept.", "Okt.", "Nov.", "Dez."];
const EN: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
const ES: [&str; 12] = ["enero", "febrero", "marzo", "abril", "mayo", "junio", "julio", "agosto", "septiembre", "octubre", "noviembre", "diciembre"];
const FR: [&str; 12] = ["janvier", "février", "mars", "avril", "mai", "juin", "juillet", "août", "septembre", "octobre", "novembre", "décembre"];
const FR_SHORT: [&str; 12] = ["janv.", "févr.", "mars", "avr.", "mai", "juin", "juil.", "août", "sept.", "oct.", "nov.", "déc."];

/// German key -> [English, Spanish, French, Chinese].
const TABLE: &[(&str, [&str; 4])] = &[
    // Sidebar and pages
    ("Suchen", ["Search", "Buscar", "Rechercher", "搜索"]),
    ("Startseite", ["Home", "Inicio", "Accueil", "主页"]),
    ("Neu", ["New", "Novedades", "Nouveautés", "新发现"]),
    ("Radio", ["Radio", "Radio", "Radio", "广播"]),
    ("Mediathek", ["Library", "Biblioteca", "Bibliothèque", "资料库"]),
    ("Angepinnt", ["Pinned", "Fijado", "Épinglé", "已置顶"]),
    ("Zuletzt hinzugefügt", ["Recently Added", "Añadido recientemente", "Ajouts récents", "最近添加"]),
    ("Künstler", ["Artists", "Artistas", "Artistes", "艺人"]),
    ("Künstler:innen", ["Artists", "Artistas", "Artistes", "艺人"]),
    ("Alben", ["Albums", "Álbumes", "Albums", "专辑"]),
    ("Titel", ["Songs", "Canciones", "Morceaux", "歌曲"]),
    ("Titel#col", ["Title", "Título", "Titre", "标题"]),
    ("Titel#one", ["Song", "Canción", "Morceau", "歌曲"]),
    ("Musikvideos", ["Music Videos", "Videoclips", "Clips vidéo", "音乐视频"]),
    ("Für dich zusammengestellt", ["Made for You", "Hecho para ti", "Pour vous", "为你推荐"]),
    ("Playlists", ["Playlists", "Playlists", "Playlists", "播放列表"]),
    ("Playlist", ["Playlist", "Playlist", "Playlist", "播放列表"]),
    ("Alle Playlists", ["All Playlists", "Todas las playlists", "Toutes les playlists", "所有播放列表"]),
    ("Album", ["Album", "Álbum", "Album", "专辑"]),
    ("Sender", ["Stations", "Emisoras", "Stations", "电台"]),
    ("Sender#one", ["Station", "Emisora", "Station", "电台"]),
    ("Top-Ergebnisse", ["Top Results", "Mejores resultados", "Meilleurs résultats", "最佳结果"]),
    ("Deine Mediathek", ["Your Library", "Tu biblioteca", "Votre bibliothèque", "你的资料库"]),
    ("Einstellungen …", ["Settings…", "Ajustes…", "Réglages…", "设置…"]),
    ("Einstellungen", ["Settings", "Ajustes", "Réglages", "设置"]),
    ("Equalizer …", ["Equalizer…", "Ecualizador…", "Égaliseur…", "均衡器…"]),
    ("Equalizer", ["Equalizer", "Ecualizador", "Égaliseur", "均衡器"]),
    // Lists
    ("Name", ["Name", "Nombre", "Nom", "名称"]),
    ("Künstler:in", ["Artist", "Artista", "Artiste", "艺人"]),
    ("Künstler#col", ["Artist", "Artista", "Artiste", "艺人"]),
    ("Länge", ["Time", "Duración", "Durée", "时长"]),
    ("{} Titel", ["{} songs", "{} canciones", "{} morceaux", "{} 首歌曲"]),
    ("Minute", ["minute", "minuto", "minute", "分钟"]),
    ("Minuten", ["minutes", "minutos", "minutes", "分钟"]),
    ("Stunde", ["hour", "hora", "heure", "小时"]),
    ("Stunden", ["hours", "horas", "heures", "小时"]),
    ("Heute aktualisiert", ["Updated Today", "Actualizado hoy", "Mis à jour aujourd'hui", "今天更新"]),
    ("Gestern aktualisiert", ["Updated Yesterday", "Actualizado ayer", "Mis à jour hier", "昨天更新"]),
    ("{} aktualisiert", ["Updated {}", "Actualizado el {}", "Mis à jour {}", "{}更新"]),
    ("Aktualisiert: {}", ["Updated {}", "Actualizado el {}", "Mis à jour le {}", "更新于 {}"]),
    ("Montag", ["Monday", "lunes", "lundi", "星期一"]),
    ("Dienstag", ["Tuesday", "martes", "mardi", "星期二"]),
    ("Mittwoch", ["Wednesday", "miércoles", "mercredi", "星期三"]),
    ("Donnerstag", ["Thursday", "jueves", "jeudi", "星期四"]),
    ("Freitag", ["Friday", "viernes", "vendredi", "星期五"]),
    ("Samstag", ["Saturday", "sábado", "samedi", "星期六"]),
    ("Sonntag", ["Sunday", "domingo", "dimanche", "星期日"]),
    // Buttons and menus
    ("Wiedergabe", ["Play", "Reproducir", "Lecture", "播放"]),
    ("Zufällige Wiedergabe", ["Shuffle", "Aleatorio", "Aléatoire", "随机播放"]),
    ("Nächster Titel", ["Play Next", "Reproducir a continuación", "Lire ensuite", "下一首播放"]),
    ("Zuletzt wiedergeben", ["Play Last", "Reproducir al final", "Lire en dernier", "最后播放"]),
    ("Zur Mediathek hinzufügen", ["Add to Library", "Añadir a la biblioteca", "Ajouter à la bibliothèque", "添加到资料库"]),
    ("Aus Mediathek löschen", ["Delete from Library", "Eliminar de la biblioteca", "Supprimer de la bibliothèque", "从资料库中删除"]),
    ("Zur Playlist hinzufügen", ["Add to Playlist", "Añadir a una playlist", "Ajouter à une playlist", "添加到播放列表"]),
    ("Neue Playlist …", ["New Playlist…", "Nueva playlist…", "Nouvelle playlist…", "新建播放列表…"]),
    ("Neue Playlist", ["New Playlist", "Nueva playlist", "Nouvelle playlist", "新建播放列表"]),
    ("Sender erstellen", ["Create Station", "Crear emisora", "Créer une station", "创建电台"]),
    ("Sender starten", ["Start Station", "Iniciar emisora", "Lancer la station", "播放电台"]),
    ("{} (Sender)", ["{} Station", "Emisora de {}", "Station {}", "{}电台"]),
    ("Sender: {}", ["Station: {}", "Emisora: {}", "Station : {}", "电台：{}"]),
    ("Favorit:in", ["Favorite", "Favorito", "Favori", "喜爱"]),
    ("Favoriten widerrufen", ["Undo Favorite", "Quitar de favoritos", "Retirer des favoris", "取消喜爱"]),
    ("Weniger vorschlagen", ["Suggest Less", "Sugerir menos", "Suggérer moins", "减少推荐"]),
    ("Aus Playlist entfernen", ["Remove from Playlist", "Eliminar de la playlist", "Retirer de la playlist", "从播放列表中移除"]),
    ("Teilen", ["Share", "Compartir", "Partager", "共享"]),
    ("Playlist anpinnen", ["Pin Playlist", "Fijar playlist", "Épingler la playlist", "置顶播放列表"]),
    ("Playlist loslösen", ["Unpin Playlist", "Dejar de fijar playlist", "Désépingler la playlist", "取消置顶播放列表"]),
    ("Album anpinnen", ["Pin Album", "Fijar álbum", "Épingler l'album", "置顶专辑"]),
    ("Album loslösen", ["Unpin Album", "Dejar de fijar álbum", "Désépingler l'album", "取消置顶专辑"]),
    ("Künstler:in anpinnen", ["Pin Artist", "Fijar artista", "Épingler l'artiste", "置顶艺人"]),
    ("Künstler:in loslösen", ["Unpin Artist", "Dejar de fijar artista", "Désépingler l'artiste", "取消置顶艺人"]),
    ("Titel anpinnen", ["Pin Song", "Fijar canción", "Épingler le morceau", "置顶歌曲"]),
    ("Titel loslösen", ["Unpin Song", "Dejar de fijar canción", "Désépingler le morceau", "取消置顶歌曲"]),
    ("Link kopieren", ["Copy Link", "Copiar enlace", "Copier le lien", "拷贝链接"]),
    ("Zum/zur Künstler:in", ["Go to Artist", "Ir al artista", "Aller à l'artiste", "前往艺人"]),
    ("Zum Album", ["Go to Album", "Ir al álbum", "Aller à l'album", "前往专辑"]),
    ("Umbenennen …", ["Rename…", "Renombrar…", "Renommer…", "重命名…"]),
    ("Umbenennen", ["Rename", "Renombrar", "Renommer", "重命名"]),
    ("Löschen …", ["Delete…", "Eliminar…", "Supprimer…", "删除…"]),
    ("Löschen", ["Clear", "Borrar", "Effacer", "清除"]),
    ("Erstellen", ["Create", "Crear", "Créer", "创建"]),
    ("Abbrechen", ["Cancel", "Cancelar", "Annuler", "取消"]),
    ("Playlist umbenennen", ["Rename Playlist", "Renombrar playlist", "Renommer la playlist", "重命名播放列表"]),
    ("Playlist löschen?", ["Delete Playlist?", "¿Eliminar playlist?", "Supprimer la playlist ?", "删除播放列表？"]),
    ("„{}“ wird aus deiner Mediathek gelöscht.", ["“{}” will be deleted from your library.", "“{}” se eliminará de tu biblioteca.", "« {} » sera supprimée de votre bibliothèque.", "“{}”将从你的资料库中删除。"]),
    ("MEHR", ["MORE", "MÁS", "PLUS", "更多"]),
    // Page sections and states
    ("Neuerscheinung", ["Latest Release", "Último lanzamiento", "Dernière sortie", "最新发行"]),
    ("Top-Titel", ["Top Songs", "Canciones principales", "Top morceaux", "热门歌曲"]),
    ("Zuletzt gesucht", ["Recently Searched", "Búsquedas recientes", "Recherches récentes", "最近搜索"]),
    ("Kategorien durchsuchen", ["Browse Categories", "Explorar categorías", "Parcourir les catégories", "浏览类别"]),
    ("Keine Ergebnisse für „{}“", ["No results for “{}”", "No hay resultados para “{}”", "Aucun résultat pour « {} »", "没有“{}”的结果"]),
    ("Konnte nicht geladen werden.", ["Couldn't load.", "No se ha podido cargar.", "Chargement impossible.", "无法载入。"]),
    ("Erneut versuchen", ["Try Again", "Reintentar", "Réessayer", "重试"]),
    ("Noch keine Künstler:innen in deiner Mediathek.", ["No artists in your library yet.", "Aún no hay artistas en tu biblioteca.", "Aucun artiste dans votre bibliothèque.", "你的资料库中还没有艺人。"]),
    ("Musikvideos zu deiner", ["Add Music Videos to", "Añade videoclips a", "Ajoutez des clips à", "将音乐视频添加到"]),
    ("Mediathek hinzufügen", ["Your Library", "tu biblioteca", "votre bibliothèque", "你的资料库"]),
    (
        "Entdecke Playlists mit neuen und beliebten Musikvideos und sammle deine Favoriten hier.",
        [
            "Discover playlists of new and popular music videos and collect your favorites here.",
            "Descubre playlists con videoclips nuevos y populares y guarda aquí tus favoritos.",
            "Découvrez des playlists de clips récents et populaires et rassemblez vos favoris ici.",
            "发现热门新音乐视频播放列表，并在此收藏你喜爱的视频。",
        ],
    ),
    ("Musikvideos entdecken", ["Discover Music Videos", "Descubrir videoclips", "Découvrir des clips", "发现音乐视频"]),
    ("Kein Liedtext verfügbar", ["No Lyrics Available", "Letra no disponible", "Paroles non disponibles", "没有可用歌词"]),
    ("Für diesen Titel ist kein Liedtext verfügbar.", ["Lyrics aren't available for this song.", "La letra de esta canción no está disponible.", "Les paroles de ce morceau ne sont pas disponibles.", "此歌曲没有可用的歌词。"]),
    ("Als Nächstes", ["Playing Next", "A continuación", "À suivre", "待播清单"]),
    ("Keine weiteren Titel", ["No more songs", "No hay más canciones", "Aucun autre morceau", "没有更多歌曲"]),
    ("Verlauf", ["History", "Historial", "Historique", "历史记录"]),
    // Artist info
    ("Geboren", ["Born", "Nacimiento", "Naissance", "出生"]),
    ("Aus", ["From", "Origen", "Origine", "来自"]),
    ("Genre", ["Genre", "Género", "Genre", "类型"]),
    ("Info", ["About", "Información", "À propos", "简介"]),
    // Settings
    ("Allgemein", ["General", "General", "Général", "通用"]),
    ("Sprache", ["Language", "Idioma", "Langue", "语言"]),
    ("Darstellungsgröße", ["Display Size", "Tamaño de visualización", "Taille d'affichage", "显示大小"]),
    ("Animationen", ["Animations", "Animaciones", "Animations", "动画"]),
    ("Animierte Cover", ["Animated Covers", "Portadas animadas", "Pochettes animées", "动态封面"]),
    ("Hohe Audioqualität (256 kbit/s)", ["High Audio Quality (256 kbps)", "Alta calidad de audio (256 kbps)", "Haute qualité audio (256 kbit/s)", "高音质（256 kbps）"]),
    ("Autoplay", ["Autoplay", "Reproducción automática", "Lecture automatique", "自动播放"]),
    ("Öffnen …", ["Open…", "Abrir…", "Ouvrir…", "打开…"]),
    ("Tastenkürzel", ["Keyboard Shortcuts", "Atajos de teclado", "Raccourcis clavier", "键盘快捷键"]),
    ("Taste drücken …", ["Press a key…", "Pulsa una tecla…", "Appuyez sur une touche…", "请按键…"]),
    ("Wiedergabe / Pause", ["Play / Pause", "Reproducir / Pausa", "Lecture / Pause", "播放 / 暂停"]),
    ("Vorheriger Titel", ["Previous Song", "Canción anterior", "Morceau précédent", "上一首"]),
    ("Lauter", ["Volume Up", "Subir volumen", "Augmenter le volume", "增大音量"]),
    ("Leiser", ["Volume Down", "Bajar volumen", "Baisser le volume", "减小音量"]),
    ("Zurück", ["Back", "Atrás", "Retour", "返回"]),
    ("Ein", ["On", "Activado", "Activé", "开"]),
    ("Der Equalizer ist aus.", ["The equalizer is off.", "El ecualizador está desactivado.", "L'égaliseur est désactivé.", "均衡器已关闭。"]),
    // Login
    ("Bei Apple Music anmelden", ["Sign In to Apple Music", "Iniciar sesión en Apple Music", "Se connecter à Apple Music", "登录 Apple Music"]),
    ("Melde dich mit deinem Apple Account an, um deine Mediathek, deine Playlists und über 100 Millionen Titel zu hören.", ["Sign in with your Apple Account to listen to your library, your playlists and over 100 million songs.", "Inicia sesión con tu cuenta de Apple para escuchar tu biblioteca, tus playlists y más de 100 millones de canciones.", "Connectez-vous avec votre compte Apple pour écouter votre bibliothèque, vos playlists et plus de 100 millions de morceaux.", "使用你的 Apple 账户登录，收听你的资料库、播放列表和超过 1 亿首歌曲。"]),
    ("Mit Apple Account anmelden", ["Sign In with Apple Account", "Iniciar sesión con la cuenta de Apple", "Se connecter avec un compte Apple", "使用 Apple 账户登录"]),
    ("Die Anmeldung wurde abgebrochen. Versuche es noch einmal.", ["Sign-in was cancelled. Please try again.", "Se canceló el inicio de sesión. Inténtalo de nuevo.", "La connexion a été annulée. Veuillez réessayer.", "登录已取消。请重试。"]),
    ("Die Anmeldung läuft direkt über Apple. Dein Passwort sieht und speichert diese App nie.", ["You sign in directly with Apple. This app never sees or stores your password.", "Inicias sesión directamente con Apple. Esta app nunca ve ni guarda tu contraseña.", "Vous vous connectez directement auprès d'Apple. Cette app ne voit ni n'enregistre jamais votre mot de passe.", "你将直接通过 Apple 登录。此 App 不会看到或存储你的密码。"]),
    ("Abmelden …", ["Sign Out …", "Cerrar sesión…", "Se déconnecter…", "退出登录…"]),
    ("Abmelden?", ["Sign Out?", "¿Cerrar sesión?", "Se déconnecter ?", "退出登录？"]),
    ("Abmelden", ["Sign Out", "Cerrar sesión", "Se déconnecter", "退出登录"]),
    ("Deine Mediathek wird von diesem PC entfernt. Du kannst dich jederzeit wieder anmelden.", ["Your library will be removed from this PC. You can sign in again at any time.", "Tu biblioteca se eliminará de este PC. Puedes volver a iniciar sesión en cualquier momento.", "Votre bibliothèque sera supprimée de ce PC. Vous pouvez vous reconnecter à tout moment.", "你的资料库将从这台电脑中移除。你可以随时重新登录。"]),
    ("System", ["System", "Sistema", "Système", "系统"]),
    // Windows: taskbar menu, notification area, window
    ("Nächster Titel#skip", ["Next Song", "Siguiente canción", "Morceau suivant", "下一首"]),
    // Equalizer presets (see `preset`)
    ("Flach#eq", ["Flat", "Plano", "Neutre", "平坦"]),
    ("Akustik#eq", ["Acoustic", "Acústico", "Acoustique", "原声"]),
    ("Bass-Booster#eq", ["Bass Booster", "Potenciador de graves", "Amplificateur de graves", "低音增强"]),
    ("Bass-Booster stark#eq", ["Bass Booster Max", "Potenciador de graves máx.", "Amplificateur de graves max.", "低音增强（强）"]),
    ("Sub-Bass#eq", ["Sub-Bass", "Subgraves", "Sub-basses", "超低音"]),
    ("Bass & Höhen#eq", ["Bass & Treble", "Graves y agudos", "Graves et aigus", "低音和高音"]),
    ("Club#eq", ["Club", "Club", "Club", "俱乐部"]),
    ("Trap / 808#eq", ["Trap / 808", "Trap / 808", "Trap / 808", "Trap / 808"]),
    ("Phonk#eq", ["Phonk", "Phonk", "Phonk", "Phonk"]),
    ("Bass-Reduzierer#eq", ["Bass Reducer", "Reductor de graves", "Réducteur de graves", "低音减弱"]),
    ("Dance#eq", ["Dance", "Dance", "Dance", "舞曲"]),
    ("Deep#eq", ["Deep", "Deep", "Deep", "深沉"]),
    ("Elektronisch#eq", ["Electronic", "Electrónica", "Électronique", "电子"]),
    ("Hip-Hop#eq", ["Hip-Hop", "Hip-hop", "Hip-hop", "嘻哈"]),
    ("Höhen-Booster#eq", ["Treble Booster", "Potenciador de agudos", "Amplificateur d'aigus", "高音增强"]),
    ("Höhen-Reduzierer#eq", ["Treble Reducer", "Reductor de agudos", "Réducteur d'aigus", "高音减弱"]),
    ("Jazz#eq", ["Jazz", "Jazz", "Jazz", "爵士"]),
    ("Klassik#eq", ["Classical", "Clásica", "Classique", "古典"]),
    ("Kleine Lautsprecher#eq", ["Small Speakers", "Altavoces pequeños", "Petits haut-parleurs", "小扬声器"]),
    ("Latin#eq", ["Latin", "Latina", "Latino", "拉丁"]),
    ("Loudness#eq", ["Loudness", "Loudness", "Loudness", "响度"]),
    ("Lounge#eq", ["Lounge", "Lounge", "Lounge", "休闲"]),
    ("Piano#eq", ["Piano", "Piano", "Piano", "钢琴"]),
    ("Pop#eq", ["Pop", "Pop", "Pop", "流行"]),
    ("R&B#eq", ["R&B", "R&B", "R&B", "节奏布鲁斯"]),
    ("Rock#eq", ["Rock", "Rock", "Rock", "摇滚"]),
    ("Sprache#eq", ["Spoken Word", "Voz hablada", "Voix parlée", "人声"]),
    ("Stimmen-Booster#eq", ["Vocal Booster", "Potenciador vocal", "Amplificateur vocal", "人声增强"]),
    ("Manuell#eq", ["Manual", "Manual", "Manuel", "手动"]),
    ("Steuerung", ["Controls", "Controles", "Commandes", "控制"]),
    ("Mediathek wird geladen …", ["Loading library …", "Cargando biblioteca…", "Chargement de la bibliothèque…", "正在载入资料库…"]),
    ("Vollbild-Player", ["Full Screen Player", "Reproductor a pantalla completa", "Lecteur plein écran", "全屏播放器"]),
    ("Dieser Computer", ["This Computer", "Este ordenador", "Cet ordinateur", "此电脑"]),
    ("Lautsprecher und Fernseher", ["Speakers & TVs", "Altavoces y televisores", "Haut-parleurs et téléviseurs", "扬声器和电视"]),
    ("Keine AirPlay-Geräte gefunden", ["No AirPlay devices found", "No se han encontrado dispositivos AirPlay", "Aucun appareil AirPlay trouvé", "未找到 AirPlay 设备"]),
    ("Verbindung mit {} fehlgeschlagen", ["Couldn't connect to {}", "No se ha podido conectar con {}", "Impossible de se connecter à {}", "无法连接到 {}"]),
    ("Apple Music öffnen", ["Open Apple Music", "Abrir Apple Music", "Ouvrir Apple Music", "打开 Apple Music"]),
    ("Beenden", ["Quit", "Salir", "Quitter", "退出"]),
    ("Steuerung im Taskleistenmenü", ["Controls in the taskbar menu", "Controles en el menú de la barra de tareas", "Commandes dans le menu de la barre des tâches", "任务栏菜单中的播放控制"]),
    ("Beim Schließen im Hintergrund weiterspielen", ["Keep playing in the background when closed", "Seguir reproduciendo en segundo plano al cerrar", "Continuer la lecture en arrière-plan à la fermeture", "关闭窗口后在后台继续播放"]),
];

#[cfg(test)]
mod tests {
    use super::{TABLE, date, set_language, tr, trf};

    #[test]
    fn translates() {
        set_language("en");
        assert_eq!(tr("Wiedergabe"), "Play");
        assert_eq!(tr("Titel#col"), "Title");
        assert_eq!(trf("{} Titel", "3"), "3 songs");
        assert_eq!(date(2025, 2, 21, false), "21 February 2025");
        assert_eq!(super::preset("Sprache"), "Spoken Word");
        assert_eq!(super::preset("Bass-Booster stark"), "Bass Booster Max");
        set_language("de");
        assert_eq!(tr("Titel#col"), "Titel");
        assert_eq!(date(2025, 2, 21, false), "21. Februar 2025");
        // Every key is unique, or the second entry would never be found.
        let mut keys: Vec<_> = TABLE.iter().map(|(k, _)| *k).collect();
        keys.sort();
        let n = keys.len();
        keys.dedup();
        assert_eq!(keys.len(), n);
    }
}
