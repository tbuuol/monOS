//! Die Sprachen des Desktops (Nutzer 2026-12-30): Englisch ab Werk, dazu Deutsch, Spanisch, Russisch, Chinesisch.
//! Im Quelltext steht der deutsche Satz, hier seine Uebersetzungen; {0}, {1} sind die Werte darin. Ein Test sieht nach, dass
//! jeder Satz da ist, dieselben Werte hat und die Schrift jedes Zeichen kennt (neue Zeichen: schrift/bauen.sh).

pub const SPRACHEN: [(&str, &str); 5] = [("en", "English"), ("de", "Deutsch"), ("es", "Español"), ("ru", "Русский"), ("zh", "中文")];

#[cfg(not(test))]
static JETZT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
#[cfg(not(test))]
fn nr() -> usize {
    JETZT.load(std::sync::atomic::Ordering::Relaxed)
}
#[cfg(not(test))]
pub fn setze(s: &str) {
    JETZT.store(lies(s), std::sync::atomic::Ordering::Relaxed);
}

// die Tests laufen nebeneinander: jeder Faden hat seine Sprache, ohne Angabe Deutsch
#[cfg(test)]
thread_local!(static JETZT: std::cell::Cell<usize> = const { std::cell::Cell::new(1) });
#[cfg(test)]
fn nr() -> usize {
    JETZT.with(|j| j.get())
}
#[cfg(test)]
pub fn setze(s: &str) {
    JETZT.with(|j| j.set(lies(s)));
}

fn lies(s: &str) -> usize {
    SPRACHEN.iter().position(|(k, _)| *k == s).unwrap_or(0)
}

/// Unbekanntes wird Englisch
pub fn gueltig(s: &str) -> &'static str {
    SPRACHEN[lies(s)].0
}

pub fn aktuell() -> &'static str {
    SPRACHEN[nr()].0
}

/// (Name dieser Sprache in ihr selbst, Kuerzel der naechsten)
pub fn name_und_naechste() -> (&'static str, &'static str) {
    (SPRACHEN[nr()].1, SPRACHEN[(nr() + 1) % SPRACHEN.len()].0)
}

/// Der Satz in der eingestellten Sprache
pub fn t(de: &str) -> &'static str {
    let Some(z) = TEXTE.iter().find(|z| z[0] == de) else {
        debug_assert!(false, "ohne Uebersetzung: {de}");
        return "?";
    };
    z[[1, 0, 2, 3, 4][nr()]]
}

/// {0}, {1} durch die Werte ersetzen
pub fn fuelle(t: &str, werte: &[String]) -> String {
    let mut aus = String::new();
    let mut rest = t;
    while let Some(i) = rest.find('{') {
        aus.push_str(&rest[..i]);
        let ziffer = rest.as_bytes().get(i + 1).filter(|c| c.is_ascii_digit()).map(|c| (c - b'0') as usize);
        match ziffer.and_then(|z| werte.get(z)).filter(|_| rest.as_bytes().get(i + 2) == Some(&b'}')) {
            Some(w) => {
                aus.push_str(w);
                rest = &rest[i + 3..];
            }
            None => {
                aus.push('{');
                rest = &rest[i + 1..];
            }
        }
    }
    aus + rest
}

#[macro_export]
macro_rules! tf {
    ($k:expr, $($a:expr),+) => { $crate::sprache::fuelle($crate::sprache::t($k), &[$($a.to_string()),+]) };
}

pub fn tausender(n: u64) -> String {
    let z = match aktuell() {
        "de" | "es" => '.',
        "ru" => '\u{a0}',
        _ => ',',
    };
    let s = n.to_string();
    let mut aus = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            aus.push(z);
        }
        aus.push(c);
    }
    aus
}

/// eine Stelle nach dem Komma
pub fn komma(x: f64) -> String {
    let s = format!("{x:.1}");
    if matches!(aktuell(), "en" | "zh") { s } else { s.replace('.', ",") }
}

/// Tag und Monat, mit Jahr wenn eines da ist
pub fn tag(j: Option<i64>, m: u32, d: u32) -> String {
    const EN: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let mit = |t: String, z: &str| j.map_or(t.clone(), |j| format!("{t}{z}{j}"));
    match aktuell() {
        "de" => format!("{d:02}.{m:02}.{}", j.map_or(String::new(), |j| j.to_string())),
        "es" => mit(format!("{d:02}/{m:02}"), "/"),
        "ru" => mit(format!("{d:02}.{m:02}"), "."),
        "zh" => format!("{}{m}月{d}日", j.map_or(String::new(), |j| format!("{j}年"))),
        _ => mit(format!("{d} {}", EN[(m as usize).clamp(1, 12) - 1]), " "),
    }
}

/// Deutsch, Englisch, Spanisch, Russisch, Chinesisch
pub const TEXTE: &[[&str; 5]] = &[
    // Bereiche
    ["Übersicht", "Overview", "Resumen", "Обзор", "概览"],
    ["Ketten", "Chains", "Cadenas", "Блокчейны", "区块链"],
    ["Dienste", "Services", "Servicios", "Службы", "服务"],
    ["Netz", "Network", "Red", "Сеть", "网络"],
    ["Protokoll", "Logs", "Registro", "Журнал", "日志"],
    ["System", "System", "Sistema", "Система", "系统"],
    // Uebersicht
    ["Mesh", "Mesh", "Mesh", "Mesh", "Mesh"],
    ["1 Verbindung", "1 connection", "1 conexión", "соединений: 1", "1 个连接"],
    ["{0} Verbindungen", "{0} connections", "{0} conexiones", "соединений: {0}", "{0} 个连接"],
    ["an", "on", "activado", "включено", "开"],
    ["aus", "off", "desactivado", "выключено", "关"],
    ["steht", "stopped", "parado", "остановлено", "已停止"],
    ["{0} von {1} laufen", "{0} of {1} running", "{0} de {1} en marcha", "работает {0} из {1}", "{0}/{1} 运行中"],
    ["keine", "none", "ninguna", "нет", "无"],
    ["Kotia-Staking", "Kotia staking", "Staking de Kotia", "Стейкинг Kotia", "Kotia 质押"],
    ["alle laufen", "all running", "todos en marcha", "все работают", "全部运行中"],
    ["steht: {0}", "stopped: {0}", "parados: {0}", "не работают: {0}", "已停止：{0}"],
    ["Arbeitsspeicher", "Memory", "Memoria", "Память", "内存"],
    ["{0} von {1} GB", "{0} of {1} GB", "{0} de {1} GB", "{0} из {1} ГБ", "{0} / {1} GB"],
    ["OS", "OS", "OS", "ОС", "系统版本"],
    ["Läuft seit", "Uptime", "En marcha", "Работает", "已运行"],
    ["{0} Minuten", "{0} minutes", "{0} minutos", "{0} мин", "{0} 分钟"],
    ["{0} Stunden", "{0} hours", "{0} horas", "{0} ч", "{0} 小时"],
    ["{0} Tagen", "{0} days", "{0} días", "{0} дн.", "{0} 天"],
    ["Daten", "Data", "Datos", "Данные", "数据"],
    ["nur im RAM, nach dem Neustart weg", "only in memory, gone after a restart", "solo en memoria, se pierden al reiniciar", "только в памяти, пропадут после перезапуска", "仅在内存中，重启后丢失"],
    ["Vom Stick", "From USB stick", "Desde USB", "С флешки", "U 盘启动"],
    ["installieren per SSH: monos-install list", "install by SSH: monos-install list", "instalar por SSH: monos-install list", "установка по SSH: monos-install list", "通过 SSH 安装：monos-install list"],
    ["Speicher", "Storage", "Almacenamiento", "Накопитель", "存储"],
    ["Platte {0}", "Disk {0}", "Disco {0}", "Диск {0}", "磁盘 {0}"],
    ["{0} % belegt · {1} GB frei", "{0} % used · {1} GB free", "{0} % ocupado · {1} GB libres", "занято {0} % · свободно {1} ГБ", "已用 {0}% · 剩余 {1} GB"],
    ["{0} vom {1}", "{0}, {1}", "{0}, {1}", "{0}, {1}", "{0}，{1}"],
    // Ketten und Dienste
    ["Nichts eingerichtet", "Nothing set up", "Nada configurado", "Ничего не настроено", "尚未设置"],
    ["{0} ausschalten?", "Turn off {0}?", "¿Desactivar {0}?", "Выключить: {0}?", "关闭{0}？"],
    ["{0} einschalten?", "Turn on {0}?", "¿Activar {0}?", "Включить: {0}?", "开启{0}？"],
    ["läuft", "running", "en marcha", "работает", "运行中"],
    ["lokal · {0}", "local · {0}", "local · {0}", "свой узел · {0}", "本地 · {0}"],
    ["lokal · startet …", "local · starting …", "local · arrancando …", "свой узел · запускается …", "本地 · 正在启动…"],
    ["geliehen · {0}", "borrowed · {0}", "prestada · {0}", "заимствовано · {0}", "借用 · {0}"],
    ["geliehen · startet …", "borrowed · starting …", "prestada · arrancando …", "заимствовано · запускается …", "借用 · 正在启动…"],
    ["geliehen · holt Blöcke · {0} % · {1}", "borrowed · fetching blocks · {0} % · {1}", "prestada · descargando bloques · {0} % · {1}", "заимствовано · загрузка блоков · {0} % · {1}", "借用 · 正在同步区块 · {0}% · {1}"],
    ["geliehen · wartet auf andere Arcades", "borrowed · waiting for other arcades", "prestada · esperando a otras arcades", "заимствовано · ждёт другие аркады", "借用 · 等待其他街机"],
    ["geliehen, aber der Dienst dafür steht", "borrowed, but its service is not running", "prestada, pero su servicio está parado", "заимствовано, но служба не работает", "借用，但其服务未运行"],
    ["lokal, eigener Knoten", "local, own node", "local, nodo propio", "свой узел", "本地，自有节点"],
    ["geliehen, von anderen Arcades", "borrowed, from other arcades", "prestada, de otras arcades", "заимствовано у других аркад", "借用，来自其他街机"],
    ["{0} (jetzt)", "{0} (now)", "{0} (ahora)", "{0} (сейчас)", "{0}（当前）"],
    ["wird umgestellt …", "changing …", "cambiando …", "переключается …", "正在切换…"],
    ["{0} läuft jetzt lokal.", "{0} now runs locally.", "{0}: ahora local.", "{0}: теперь свой узел.", "{0} 现在使用本地节点。"],
    ["{0} ist jetzt geliehen.", "{0} is now borrowed.", "{0}: ahora prestada.", "{0}: теперь заимствуется.", "{0} 现在为借用。"],
    ["Dafür muss der Admin laufen (Bereich Dienste).", "The admin must be running for this (area Services).", "Para esto el Admin debe estar en marcha (sección Servicios).", "Для этого должен работать Админ (раздел Службы).", "为此管理必须处于运行状态（见服务）。"],
    ["Der Admin antwortet nicht.", "The admin does not answer.", "El Admin no responde.", "Админ не отвечает.", "管理没有响应。"],
    ["Coins gehen weiter. Namen, Token, Nachrichten und Tausch auf ARCADE bleiben stehen, bis der eigene Knoten wieder läuft.", "Coins keep working. Names, tokens, messages and swaps on ARCADE stand still until the own node runs again.", "Las monedas siguen funcionando. Los nombres, tokens, mensajes e intercambios en ARCADE se detienen hasta que vuelva el nodo propio.", "Монеты работают. Имена, токены, сообщения и обмены в ARCADE остановятся, пока свой узел не заработает снова.", "币可继续使用。ARCADE 上的名称、代币、消息和兑换将停止更新，直到自有节点重新运行。"],
    ["Das Wallet für diese Kette geht dann nicht. Laufende Tausche mit ihr bewacht niemand.", "The wallet for this chain will not work. Nobody watches running swaps with it.", "La cartera de esta cadena no funcionará. Nadie vigilará los intercambios en curso con ella.", "Кошелёк этой сети не будет работать. Текущие обмены с ней никто не контролирует.", "该链的钱包将无法使用，与它相关的进行中兑换将无人看守。"],
    ["läuft · nur Anzeige", "running · view only", "en marcha · solo lectura", "работает · только просмотр", "运行中 · 仅显示"],
    ["startet …", "starting …", "arrancando …", "запускается …", "正在启动…"],
    ["hält an …", "stopping …", "deteniéndose …", "останавливается …", "正在停止…"],
    ["lokal · holt Blöcke · {0} % · {1}", "local · fetching blocks · {0} % · {1}", "local · descargando bloques · {0} % · {1}", "свой узел · загрузка блоков · {0} % · {1}", "本地 · 正在同步区块 · {0}% · {1}"],
    ["steht, sollte laufen", "stopped, should be running", "parado, debería funcionar", "не работает, а должно", "已停止，本应运行"],
    ["an, aber der Wächter antwortet nicht", "on, but its watcher does not answer", "activado, pero su vigilante no responde", "включено, но сторож не отвечает", "已开启，但监控程序无响应"],
    ["wird eingeschaltet …", "turning on …", "activando …", "включается …", "正在开启…"],
    ["wird ausgeschaltet …", "turning off …", "desactivando …", "выключается …", "正在关闭…"],
    ["{0} ist eingeschaltet.", "{0} is on.", "{0}: activado.", "{0}: включено.", "{0}已开启。"],
    ["{0} ist ausgeschaltet.", "{0} is off.", "{0}: desactivado.", "{0}: выключено.", "{0}已关闭。"],
    ["{0} startet nicht", "{0} does not start", "{0} no arranca", "{0} не запускается", "{0} 无法启动"],
    ["{0} hält nicht an", "{0} does not stop", "{0} no se detiene", "{0} не останавливается", "{0} 无法停止"],
    ["war schon so", "it already was", "ya estaba así", "уже так и было", "状态未变"],
    ["Webseite", "Website", "Sitio web", "Сайт", "网站"],
    ["Admin", "Admin", "Admin", "Админ", "管理"],
    ["ARCADE-Knoten", "ARCADE node", "Nodo ARCADE", "Узел ARCADE", "ARCADE 节点"],
    ["Ledger", "Ledger", "Ledger", "Ledger", "账本"],
    ["Faucet", "Faucet", "Faucet", "Кран", "水龙头"],
    ["Explorer", "Explorers", "Exploradores", "Обозреватели", "区块浏览器"],
    ["Geliehene Ketten", "Borrowed chains", "Prestadas", "Заимствованные", "借用链"],
    ["LiteWorldsQuest", "LiteWorldsQuest", "LiteWorldsQuest", "LiteWorldsQuest", "LiteWorldsQuest"],
    ["Ketten-Programm", "Chain program", "Prog. de cadenas", "Программа узлов", "区块链程序"],
    ["Kotia-Signierer", "Kotia signer", "Firmador Kotia", "Подпись Kotia", "Kotia 签名器"],
    ["Miner", "Miner", "Minero", "Майнер", "矿机"],
    ["Die Arcade-Seite, das Spiel im Browser und die Admin-Seite sind dann nicht erreichbar.", "The arcade page, the game in the browser and the admin page can then not be reached.", "La página de la arcade, el juego en el navegador y la página de administración dejarán de estar accesibles.", "Страница аркады, игра в браузере и страница администратора станут недоступны.", "之后将无法访问街机页面、浏览器游戏和管理页面。"],
    ["Wallet, Nachrichten und Faucet gehen dann nicht. Laufende Tausche bewacht dann niemand.", "Wallet, messages and faucet will not work. Nobody watches over running swaps then.", "La cartera, los mensajes y el faucet no funcionarán. Nadie vigilará los intercambios en curso.", "Кошелёк, сообщения и кран не будут работать. Текущие обмены останутся без присмотра.", "钱包、消息和水龙头将无法使用。进行中的兑换将无人看守。"],
    ["Andere Arcades sehen diese Box dann nicht, geliehene Ketten fehlen.", "Other arcades do not see this box then, and borrowed chains are missing.", "Las demás arcades no verán esta caja y faltarán las cadenas prestadas.", "Другие аркады не увидят этот узел, заимствованные сети пропадут.", "其他街机将看不到本机，借用的链也会缺失。"],
    ["Namen und Coins auf ARCADE gehen dann nicht.", "Names and coins on ARCADE will not work.", "Los nombres y monedas en ARCADE no funcionarán.", "Имена и монеты в ARCADE не будут работать.", "ARCADE 上的名称和币将无法使用。"],
    ["Namen, Apps und Tausch auf ARCADE gehen dann nicht.", "Names, apps and swaps on ARCADE will not work.", "Los nombres, apps e intercambios en ARCADE no funcionarán.", "Имена, приложения и обмен в ARCADE не будут работать.", "ARCADE 上的名称、应用和兑换将无法使用。"],
    ["Pepecoin, Dogecoin und DigiByte gehen dann nicht.", "Pepecoin, Dogecoin and DigiByte will not work.", "Pepecoin, Dogecoin y DigiByte no funcionarán.", "Pepecoin, Dogecoin и DigiByte не будут работать.", "Pepecoin、Dogecoin 和 DigiByte 将无法使用。"],
    ["Wer gerade spielt, fliegt raus.", "Anyone playing right now is thrown out.", "Quien esté jugando será expulsado.", "Все, кто сейчас играет, будут отключены.", "正在游戏的玩家会被断开。"],
    ["Das Staking steht dann, und Namen und Nachrichten auf Kotia gehen nicht.", "Staking stops then, and names and messages on Kotia will not work.", "El staking se detendrá y los nombres y mensajes en Kotia no funcionarán.", "Стейкинг остановится, имена и сообщения в Kotia не будут работать.", "质押将停止，Kotia 上的名称和消息也无法使用。"],
    ["Er läuft bis zum Ausschalten oder bis zum nächsten Neustart.", "It runs until you turn it off or until the next restart.", "Funcionará hasta que lo desactives o hasta el próximo reinicio.", "Он работает до выключения или до следующего перезапуска.", "它会一直运行，直到关闭或下次重启。"],
    // Netz
    ["verbunden · {0}", "connected · {0}", "conectado · {0}", "подключено · {0}", "已连接 · {0}"],
    ["verbunden mit {0}", "connected to {0}", "conectado a {0}", "подключено к {0}", "已连接到 {0}"],
    ["verbunden", "connected", "conectado", "подключено", "已连接"],
    ["nicht verbunden", "not connected", "sin conexión", "нет соединения", "未连接"],
    ["Kabel {0}", "Cable {0}", "Cable {0}", "Кабель {0}", "有线 {0}"],
    ["WLAN {0}", "Wi-Fi {0}", "Wi-Fi {0}", "Wi-Fi {0}", "Wi-Fi {0}"],
    ["Adresse", "Address", "Dirección", "Адрес", "地址"],
    ["Adresse IPv6", "IPv6 address", "Dirección IPv6", "Адрес IPv6", "IPv6 地址"],
    ["Router", "Router", "Router", "Роутер", "路由器"],
    ["keiner", "none", "ninguno", "нет", "无"],
    ["Monitor im Browser", "Monitor in browser", "Monitor (web)", "Монитор (веб)", "网页监控"],
    ["SSH-Fingerabdruck", "SSH fingerprint", "Huella SSH", "Отпечаток SSH", "SSH 指纹"],
    ["WLAN", "Wi-Fi", "Wi-Fi", "Wi-Fi", "Wi-Fi"],
    ["einrichten …", "set up …", "configurar …", "настроить …", "设置…"],
    ["WLAN behalten", "Keep Wi-Fi", "Conservar Wi-Fi", "Оставить Wi-Fi", "保留 Wi-Fi"],
    ["noch {0} Sekunden, dann zurück", "{0} seconds left, then back", "quedan {0} segundos, luego se revierte", "ещё {0} с, затем откат", "剩余 {0} 秒，之后恢复"],
    ["Neues WLAN behalten?", "Keep the new Wi-Fi?", "¿Conservar el nuevo Wi-Fi?", "Оставить новый Wi-Fi?", "保留新的 Wi-Fi？"],
    ["Name des WLANs: {0}", "Wi-Fi name: {0}", "Nombre del Wi-Fi: {0}", "Имя сети Wi-Fi: {0}", "Wi-Fi 名称：{0}"],
    ["Passwort für „{0}“ (leer = offenes Netz): {1}", "Password for “{0}” (empty = open network): {1}", "Contraseña de «{0}» (vacío = red abierta): {1}", "Пароль для «{0}» (пусто = открытая сеть): {1}", "“{0}”的密码（留空 = 开放网络）：{1}"],
    ["Bitte den Namen des WLANs eingeben.", "Please enter the name of the Wi-Fi.", "Introduce el nombre del Wi-Fi.", "Введите имя сети Wi-Fi.", "请输入 Wi-Fi 名称。"],
    ["Mindestens 8 Zeichen, oder leer für ein offenes Netz.", "At least 8 characters, or empty for an open network.", "Al menos 8 caracteres, o vacío para una red abierta.", "Не менее 8 символов или пусто для открытой сети.", "至少 8 个字符，开放网络请留空。"],
    ["Name oder Passwort passt nicht.", "Name or password is not valid.", "El nombre o la contraseña no son válidos.", "Имя или пароль не подходят.", "名称或密码无效。"],
    ["WLAN eingetragen. Geht es, dann bitte „WLAN behalten“ wählen, sonst nimmt die Box es zurück.", "Wi-Fi saved. If it works, please choose “Keep Wi-Fi”, otherwise the box takes it back.", "Wi-Fi guardado. Si funciona, elige «Conservar Wi-Fi»; si no, la caja lo revierte.", "Wi-Fi сохранён. Если работает, выберите «Оставить Wi-Fi», иначе всё вернётся назад.", "Wi-Fi 已保存。如果可用，请选择“保留 Wi-Fi”，否则会自动恢复。"],
    ["WLAN nicht eingetragen. {0}", "Wi-Fi not saved. {0}", "Wi-Fi no guardado. {0}", "Wi-Fi не сохранён. {0}", "Wi-Fi 未保存。{0}"],
    ["WLAN bleibt.", "Wi-Fi stays.", "El Wi-Fi se conserva.", "Wi-Fi остаётся.", "Wi-Fi 已保留。"],
    ["Das ging nicht. Bitte noch einmal einrichten.", "That did not work. Please set it up again.", "No ha funcionado. Configúralo de nuevo.", "Не получилось. Настройте ещё раз.", "操作失败，请重新设置。"],
    // Protokoll
    ["Protokoll: {0}", "Log: {0}", "Registro: {0}", "Журнал: {0}", "日志：{0}"],
    ["letzte Meldungen lesen", "read the latest messages", "leer los últimos mensajes", "последние сообщения", "查看最新消息"],
    ["Keine Meldungen.", "No messages.", "No hay mensajes.", "Нет сообщений.", "没有消息。"],
    // System
    ["Version", "Version", "Versión", "Версия", "版本"],
    ["Update wartet", "Update waiting", "Actualización", "Обновление", "待更新"],
    ["{0}, kommt beim Neustart", "{0}, comes with the restart", "{0}, se aplica al reiniciar", "{0}, после перезапуска", "{0}，重启后生效"],
    ["Vorheriges OS", "Previous OS", "OS anterior", "Прежняя ОС", "上一版系统"],
    ["Vorheriges OS nehmen und neu starten?", "Go back to the previous OS and restart?", "¿Volver al OS anterior y reiniciar?", "Вернуть прежнюю ОС и перезапустить?", "恢复上一版系统并重启？"],
    ["Seite, Spiel und Ketten sind einige Minuten weg. Der Miner ist danach aus.", "Page, game and chains are gone for some minutes. The miner is off afterwards.", "La página, el juego y las cadenas no estarán durante unos minutos. Después el minero queda desactivado.", "Сайт, игра и блокчейны будут недоступны несколько минут. Майнер после этого выключен.", "网站、游戏和区块链将中断几分钟。之后矿机处于关闭状态。"],
    ["Sprache", "Language", "Idioma (Language)", "Язык (Language)", "语言 (Language)"],
    ["Schriftgröße", "Font size", "Tamaño de letra", "Размер шрифта", "字体大小"],
    ["klein", "small", "pequeño", "мелкий", "小"],
    ["normal", "normal", "normal", "обычный", "标准"],
    ["groß", "large", "grande", "крупный", "大"],
    ["Tastatur", "Keyboard", "Teclado", "Клавиатура", "键盘"],
    ["deutsch", "German", "alemán", "немецкая", "德语"],
    ["englisch", "English (US)", "inglés (EE. UU.)", "английская (США)", "英语（美国）"],
    ["PIN", "PIN", "PIN", "PIN", "PIN"],
    ["aus, jeder hier kann schalten", "off, anyone here can switch things", "sin PIN, cualquiera puede cambiar cosas", "нет, управлять может любой", "关闭，任何人都可操作"],
    ["Neu starten", "Restart", "Reiniciar", "Перезапустить", "重新启动"],
    ["Box neu starten?", "Restart the box?", "¿Reiniciar la caja?", "Перезапустить устройство?", "重新启动本机？"],
    ["Ausschalten", "Shut down", "Apagar", "Выключить", "关机"],
    ["Box ausschalten?", "Shut down the box?", "¿Apagar la caja?", "Выключить устройство?", "关闭本机？"],
    ["Danach geht sie nur noch am Gerät selbst wieder an.", "After that it can only be turned on at the device itself.", "Después solo se podrá encender en el propio equipo.", "Включить его потом можно только на самом устройстве.", "之后只能在设备上手动开机。"],
    ["Die Box schaltet sich aus. Die Dienste werden sauber beendet, das kann einige Minuten dauern.", "The box is shutting down. The services are stopped cleanly, this can take some minutes.", "La caja se está apagando. Los servicios se cierran correctamente; puede tardar unos minutos.", "Устройство выключается. Службы завершаются корректно, это может занять несколько минут.", "本机正在关机。服务会正常结束，可能需要几分钟。"],
    ["Die Box startet neu. Die Dienste werden sauber beendet, das kann einige Minuten dauern.", "The box is restarting. The services are stopped cleanly, this can take some minutes.", "La caja se está reiniciando. Los servicios se cierran correctamente; puede tardar unos minutos.", "Устройство перезапускается. Службы завершаются корректно, это может занять несколько минут.", "本机正在重启。服务会正常结束，可能需要几分钟。"],
    ["Das vorherige OS ließ sich nicht nehmen. Es bleibt alles, wie es ist.", "Going back to the previous OS did not work. Everything stays as it is.", "No se pudo volver al OS anterior. Todo queda como está.", "Вернуть прежнюю ОС не удалось. Всё остаётся как есть.", "无法恢复上一版系统，一切保持不变。"],
    ["Das ging nicht. Bitte per SSH nachsehen.", "That did not work. Please have a look by SSH.", "No ha funcionado. Compruébalo por SSH.", "Не получилось. Проверьте по SSH.", "操作失败，请通过 SSH 检查。"],
    // PIN
    ["PIN: {0}", "PIN: {0}", "PIN: {0}", "PIN: {0}", "PIN：{0}"],
    ["Neue PIN, 4 bis 12 Ziffern: {0}", "New PIN, 4 to 12 digits: {0}", "Nuevo PIN, de 4 a 12 dígitos: {0}", "Новый PIN, от 4 до 12 цифр: {0}", "新 PIN，4 到 12 位数字：{0}"],
    ["Noch einmal zur Sicherheit: {0}", "Once more to be sure: {0}", "Otra vez para confirmar: {0}", "Ещё раз для проверки: {0}", "请再输入一次：{0}"],
    ["PIN ändern", "Change PIN", "Cambiar PIN", "Изменить PIN", "更改 PIN"],
    ["PIN entfernen", "Remove PIN", "Quitar PIN", "Убрать PIN", "移除 PIN"],
    ["Mindestens 4 Ziffern.", "At least 4 digits.", "Al menos 4 dígitos.", "Не менее 4 цифр.", "至少 4 位数字。"],
    ["Die beiden waren verschieden. Bitte von vorn.", "The two were different. Please start again.", "No coinciden. Empieza de nuevo.", "Они не совпали. Начните заново.", "两次输入不一致，请重新开始。"],
    ["Zu viele falsche Versuche. Bitte {0} Sekunden warten.", "Too many wrong tries. Please wait {0} seconds.", "Demasiados intentos fallidos. Espera {0} segundos.", "Слишком много ошибок. Подождите {0} с.", "错误次数过多，请等待 {0} 秒。"],
    ["Fünfmal falsch. Bitte eine Minute warten.", "Wrong five times. Please wait one minute.", "Cinco intentos fallidos. Espera un minuto.", "Пять ошибок подряд. Подождите минуту.", "已错误五次，请等待一分钟。"],
    ["Falsche PIN, noch ein Versuch.", "Wrong PIN, one try left.", "PIN incorrecto, queda un intento.", "Неверный PIN, осталась одна попытка.", "PIN 错误，还剩 1 次机会。"],
    ["Falsche PIN, noch {0} Versuche.", "Wrong PIN, {0} tries left.", "PIN incorrecto, quedan {0} intentos.", "Неверный PIN, осталось попыток: {0}.", "PIN 错误，还剩 {0} 次机会。"],
    ["PIN nicht entfernt: {0}", "PIN not removed: {0}", "PIN no eliminado: {0}", "PIN не убран: {0}", "PIN 未移除：{0}"],
    ["PIN entfernt. Jetzt kann jeder an der Tastatur schalten.", "PIN removed. Now anyone at the keyboard can switch things.", "PIN eliminado. Ahora cualquiera puede cambiar cosas con el teclado.", "PIN убран. Теперь управлять с клавиатуры может любой.", "PIN 已移除。现在任何人都可以用键盘操作。"],
    ["Die PIN braucht 4 bis 12 Ziffern.", "The PIN needs 4 to 12 digits.", "El PIN debe tener de 4 a 12 dígitos.", "PIN должен содержать от 4 до 12 цифр.", "PIN 需要 4 到 12 位数字。"],
    ["PIN nicht gespeichert: {0}", "PIN not saved: {0}", "PIN no guardado: {0}", "PIN не сохранён: {0}", "PIN 未保存：{0}"],
    ["PIN gesetzt. Sie wird ab jetzt vor dem Schalten gefragt.", "PIN set. From now on it is asked before switching.", "PIN guardado. Desde ahora se pedirá antes de cambiar algo.", "PIN задан. Теперь он спрашивается перед каждым изменением.", "PIN 已设置。今后操作前会要求输入。"],
    ["Die PIN ist wieder zu. Bitte noch einmal.", "The PIN is needed again. Please try once more.", "Hace falta el PIN otra vez. Inténtalo de nuevo.", "Снова нужен PIN. Попробуйте ещё раз.", "需要重新输入 PIN，请再试一次。"],
    ["Bitte noch einmal von vorn.", "Please start again.", "Empieza de nuevo.", "Начните заново.", "请重新开始。"],
    // Antworten des Helfers
    ["unbekannt", "unknown", "desconocido", "неизвестно", "未知"],
    ["Das läuft schon.", "That is already under way.", "Eso ya está en marcha.", "Это уже выполняется.", "正在执行中。"],
    ["Die Box fährt gerade herunter.", "The box is shutting down right now.", "La caja se está apagando.", "Устройство сейчас выключается.", "本机正在关机。"],
    ["Der Helfer antwortet nicht.", "The helper does not answer.", "El asistente no responde.", "Помощник не отвечает.", "后台助手无响应。"],
    ["Nicht gespeichert: {0}", "Not saved: {0}", "No guardado: {0}", "Не сохранено: {0}", "未保存：{0}"],
    ["Einen Moment …", "One moment …", "Un momento …", "Секунду …", "请稍候…"],
    // Hilfe
    ["Hilfe", "Help", "Ayuda", "Справка", "帮助"],
    ["1 bis 6: Bereich wechseln", "1 to 6: change the area", "1 a 6: cambiar de sección", "1–6: сменить раздел", "1 到 6：切换栏目"],
    ["↑ ↓: wählen", "↑ ↓: select", "↑ ↓: elegir", "↑ ↓: выбор", "↑ ↓：选择"],
    ["→ oder Enter: Bereich öffnen", "→ or Enter: open the area", "→ o Enter: abrir la sección", "→ или Enter: открыть раздел", "→ 或 Enter：打开栏目"],
    ["Enter: ändern, danach kommt eine Rückfrage", "Enter: change, you are asked before it happens", "Enter: cambiar, antes se pide confirmación", "Enter: изменить, сначала будет вопрос", "Enter：更改，执行前会先确认"],
    ["← oder Esc: zurück", "← or Esc: back", "← o Esc: volver", "← или Esc: назад", "← 或 Esc：返回"],
    ["Bild auf, Bild ab: im Protokoll blättern", "Page up, Page down: scroll in the log", "Re Pág, Av Pág: moverse por el registro", "PgUp, PgDn: листать журнал", "PgUp、PgDn：翻阅日志"],
    ["Nach 10 Minuten geht der Bildschirm aus. Die nächste Taste weckt ihn nur auf.", "After 10 minutes the screen goes dark. The next key only wakes it up.", "Tras 10 minutos la pantalla se apaga. La siguiente tecla solo la despierta.", "Через 10 минут экран гаснет. Следующая клавиша только включает его.", "10 分钟后屏幕变暗，下一次按键只会唤醒它。"],
    ["PIN vergessen: per SSH die Datei /state/desk/pin löschen.", "PIN forgotten: delete the file /state/desk/pin by SSH.", "PIN olvidado: borra por SSH el archivo /state/desk/pin.", "Забыли PIN: удалите по SSH файл /state/desk/pin.", "忘记 PIN：通过 SSH 删除文件 /state/desk/pin。"],
    // Tastenzeile (drei Leerzeichen trennen)
    ["Enter Ja   Esc Nein", "Enter Yes   Esc No", "Enter Sí   Esc No", "Enter Да   Esc Нет", "Enter 是   Esc 否"],
    ["Enter weiter   Esc abbrechen", "Enter continue   Esc cancel", "Enter seguir   Esc cancelar", "Enter далее   Esc отмена", "Enter 继续   Esc 取消"],
    ["↑↓ wählen   Enter nehmen   Esc zurück", "↑↓ select   Enter take   Esc back", "↑↓ elegir   Enter aceptar   Esc volver", "↑↓ выбор   Enter принять   Esc назад", "↑↓ 选择   Enter 确定   Esc 返回"],
    ["↑↓ blättern   Ende neueste   Esc zurück", "↑↓ scroll   End newest   Esc back", "↑↓ mover   Fin lo último   Esc volver", "↑↓ листать   End новые   Esc назад", "↑↓ 翻阅   End 最新   Esc 返回"],
    ["Esc zurück", "Esc back", "Esc volver", "Esc назад", "Esc 返回"],
    ["1-6 Bereich   → öffnen   ? Hilfe", "1-6 area   → open   ? help", "1-6 sección   → abrir   ? ayuda", "1-6 раздел   → открыть   ? справка", "1-6 栏目   → 打开   ? 帮助"],
    ["↑↓ wählen   Enter ändern   ← zurück", "↑↓ select   Enter change   ← back", "↑↓ elegir   Enter cambiar   ← volver", "↑↓ выбор   Enter изменить   ← назад", "↑↓ 选择   Enter 更改   ← 返回"],
    ["↑↓ wählen   ← zurück   ? Hilfe", "↑↓ select   ← back   ? help", "↑↓ elegir   ← volver   ? ayuda", "↑↓ выбор   ← назад   ? справка", "↑↓ 选择   ← 返回   ? 帮助"],
];

#[cfg(test)]
mod tests {
    use super::*;

    fn quellen() -> String {
        // ohne die Tests am Ende jeder Datei
        [include_str!("ui.rs"), include_str!("helfer.rs"), include_str!("pin.rs"), include_str!("main.rs")].map(|q| q.split("#[cfg(test)]\nmod tests").next().unwrap()).concat()
    }

    fn werte(t: &str) -> Vec<&str> {
        let mut w: Vec<&str> = t.match_indices('{').map(|(i, _)| &t[i..i + 3]).collect();
        w.sort();
        w
    }

    #[test]
    fn jeder_satz_ist_uebersetzt_und_gebraucht() {
        let q = quellen();
        for (i, z) in TEXTE.iter().enumerate() {
            assert!(!TEXTE[..i].iter().any(|x| x[0] == z[0]), "doppelt: {}", z[0]);
            assert!(q.contains(&format!("\"{}\"", z[0])), "unbenutzt: {}", z[0]);
            for x in z {
                assert!(!x.is_empty() && werte(x) == werte(z[0]), "Werte in {x}");
                // die Tastenzeile hat in jeder Sprache gleich viele Teile
                assert_eq!(x.split("   ").count(), z[0].split("   ").count(), "{x}");
            }
        }
        let mut n = 0;
        for such in ["t(\"", "tf!(\""] {
            for (i, _) in q.match_indices(such) {
                if q[..i].ends_with(|c: char| c.is_alphanumeric() || c == '_') {
                    continue;
                }
                let s = q[i + such.len()..].split('"').next().unwrap();
                assert!(TEXTE.iter().any(|z| z[0] == s), "fehlt: {s}");
                n += 1;
            }
        }
        assert!(n > 90, "{n}");
    }

    #[test]
    fn die_schrift_kennt_jedes_zeichen() {
        let s = crate::gitter::Schrift::neu();
        let mut fehlt: Vec<char> = TEXTE.iter().flatten().chain(SPRACHEN.iter().map(|(_, n)| n)).flat_map(|t| t.chars()).chain("年月日".chars()).filter(|c| !s.kennt(*c)).collect();
        fehlt.sort();
        fehlt.dedup();
        assert!(fehlt.is_empty(), "{fehlt:?}");
    }

    #[test]
    fn werte_zahlen_und_tage() {
        assert_eq!(fuelle("{0} von {1} {x} {", &["{1}".into(), "b".into()]), "{1} von b {x} {");
        for (s, zahl, k, kurz, lang) in [("en", "1,568,706", "3.5", "30 Dec", "30 Dec 2026"), ("de", "1.568.706", "3,5", "30.12.", "30.12.2026"), ("es", "1.568.706", "3,5", "30/12", "30/12/2026"), ("ru", "1\u{a0}568\u{a0}706", "3,5", "30.12", "30.12.2026"), ("zh", "1,568,706", "3.5", "12月30日", "2026年12月30日")] {
            setze(s);
            assert_eq!((tausender(1568706).as_str(), komma(3.5).as_str(), tag(None, 12, 30).as_str(), tag(Some(2026), 12, 30).as_str()), (zahl, k, kurz, lang));
        }
        setze("quatsch");
        assert_eq!((aktuell(), gueltig("ru"), gueltig("x")), ("en", "ru", "en"));
    }
}
