#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
// the NetworkManager and pkexec code is Linux-only; Windows runs the node as a plain child process
#![cfg_attr(windows, allow(dead_code))]

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::fs;
use std::io::{Read, Write};
use std::net::TcpStream;
#[cfg(unix)]
use std::os::unix::fs::{MetadataExt, PermissionsExt};
#[cfg(unix)]
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager, State, Url, WindowEvent};

#[cfg(unix)]
const DEFAULT_ADMIN: &str = "unix:///run/yggdrasil-gui.sock";
// Windows: a port of our own, so an installed Yggdrasil service (9001) can keep running.
// shortcut: like the official Windows service, any local program may use this admin API; use a named pipe if that matters
#[cfg(windows)]
const DEFAULT_ADMIN: &str = "tcp://127.0.0.1:9101";
const AUTO_PEERS: usize = 3;
const DOWN: &str = "Yggdrasil is not running";

// Commands run in parallel: hold this from reading yggdrasil.conf until it is written back,
// or two quick edits overwrite each other (and a first run could create two identities).
static CONF: Mutex<()> = Mutex::new(());
fn conf_lock() -> std::sync::MutexGuard<'static, ()> {
    CONF.lock().unwrap_or_else(|e| e.into_inner())
}

// Runs as root via pkexec (or as the user when there is no TUN, then $5 is empty). Starts yggdrasil, hands the admin
// socket to the desktop user, and stops yggdrasil as soon as the GUI closes our stdin (disconnect, quit or crash).
// Everything in the user's folders may have been swapped by any program of theirs, so root reads those files with the
// user's own permissions (a link to a root-only file fails) and runs only a copy matching the AppImage's checksum.
const ROOT_SCRIPT: &str = r#"
BIN="$1"; CONF="$2"; SOCK="$3"; U="$4"; SUM="$5"; KEY="$6"
if [ -n "$SUM" ]; then
  D=/run/yggdrasil-gui; umask 077; mkdir -p "$D"; chmod 755 "$D"
  me() { setpriv --reuid="$U" --regid="$(id -g "$U")" --clear-groups cat -- "$1"; }
  me "$BIN" > "$D/yggdrasil" && me "$CONF" > "$D/run.conf" || exit 3
  if [ -n "$KEY" ]; then me "$KEY" > "$D/key.pem" || exit 3; fi
  echo "$SUM  $D/yggdrasil" | sha256sum -c --status || { echo "yggdrasil does not match the copy shipped with this app" >&2; exit 3; }
  chmod 700 "$D/yggdrasil"; BIN="$D/yggdrasil"; CONF="$D/run.conf"
fi
exec 3<&0 # background jobs get /dev/null as stdin unless redirected explicitly
"$BIN" -useconffile "$CONF" & P=$!
if [ -n "$SOCK" ]; then
  i=0
  while [ ! -S "$SOCK" ] && [ $i -lt 150 ] && kill -0 $P 2>/dev/null; do sleep 0.1; i=$((i+1)); done
  [ -S "$SOCK" ] && [ ! -L "$SOCK" ] && chown -h "$U" "$SOCK"
fi
( cat <&3 >/dev/null; kill $P 2>/dev/null ) &
W=$!
wait $P; R=$?
kill $W 2>/dev/null
exit $R
"#;

// One-time root install so NetworkManager (GNOME/KDE network settings, nmcli) can run the node as a VPN.
// $1 is a user-owned staging dir holding the files (root cannot read inside the AppImage mount), so anything
// could be there: copy it where only root writes and install only if it matches the AppImage's checksums ($2).
const INSTALL_SCRIPT: &str = r#"
set -e
S=/run/yggdrasil-gui/stage
# files left by a node run without NetworkManager carry an SELinux label its plugin may not touch
rm -rf /run/yggdrasil-gui /run/yggdrasil-gui.sock
mkdir -p /run/yggdrasil-gui; mkdir -m 700 "$S"
for f in yggdrasil nm-yggdrasil-service nm-yggdrasil-service.name nm-yggdrasil-service.conf; do cp -- "$1/$f" "$S/$f"; done
cd "$S"
printf '%s\n' "$2" | sha256sum -c --status || { echo "the files to install do not match this app" >&2; exit 3; }
set -- "$S"
D=/usr/local/libexec/yggdrasil-gui
V=/etc/NetworkManager/VPN
NEW=0; [ -d "$V" ] || NEW=1
install -d -m755 "$D" "$V" /etc/dbus-1/system.d
install -m755 "$1/yggdrasil" "$1/nm-yggdrasil-service" "$D/"
install -m644 "$1/nm-yggdrasil-service.conf" /etc/dbus-1/system.d/
busctl call org.freedesktop.DBus /org/freedesktop/DBus org.freedesktop.DBus ReloadConfig >/dev/null 2>&1 || true
# NetworkManager starts watching a folder that didn't exist only a few seconds after it appears,
# and only sees files created after that: wait, then (re)create the plugin file
[ "$NEW" = 1 ] && sleep 6
rm -f "$V/nm-yggdrasil-service.name"
install -m644 "$1/nm-yggdrasil-service.name" "$V/"
rm -rf "$S"
"#;
const UNINSTALL_SCRIPT: &str = r#"
# first, while NetworkManager may still talk to the plugin; after the policy is gone it can't stop it
nmcli connection down id Yggdrasil >/dev/null 2>&1 || true
rm -f /etc/NetworkManager/VPN/nm-yggdrasil-service.name /etc/dbus-1/system.d/nm-yggdrasil-service.conf
rm -rf /usr/local/libexec/yggdrasil-gui
busctl call org.freedesktop.DBus /org/freedesktop/DBus org.freedesktop.DBus ReloadConfig >/dev/null 2>&1 || true
"#;
const NM_LIB: &str = "/usr/local/libexec/yggdrasil-gui";
const NM_NAME: &str = "/etc/NetworkManager/VPN/nm-yggdrasil-service.name";
const NM_DBUS: &str = "/etc/dbus-1/system.d/nm-yggdrasil-service.conf";
const NM_CONN: &str = "Yggdrasil";
const NM_SERVICE: &str = "org.freedesktop.NetworkManager.yggdrasil";
// Right after the first install NetworkManager needs a few seconds to notice the plugin, so retry that one error.
const NM_UP: &str = r#"
for i in 1 2 3 4 5 6 7 8 9 10; do
  out=$(nmcli --wait 30 connection up "$1" 2>&1) && exit 0
  case "$out" in *"was not installed"*) sleep 1 ;; *) break ;; esac
done
echo "$out" >&2
exit 1
"#;

#[derive(Default)]
struct Daemon {
    child: Option<Child>, // pkexec root script (fallback) or `nmcli connection up` (system VPN)
    nm: bool,
    error: Option<String>,
    admin: String,
}

#[derive(Serialize, Deserialize)]
struct Settings {
    auto_peers: bool,
    #[serde(default = "yes")]
    system_vpn: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { auto_peers: true, system_vpn: true }
    }
}

fn yes() -> bool {
    true
}

struct Paths {
    res: PathBuf,
    cfg: PathBuf,
    bin: PathBuf,
    data: PathBuf,
}

impl Paths {
    fn conf(&self) -> PathBuf {
        self.cfg.join("yggdrasil.conf")
    }
    fn settings(&self) -> PathBuf {
        self.cfg.join("settings.json")
    }
}

/// A command for a host program (nmcli, python3, pkexec…) without the AppImage's
/// LD_LIBRARY_PATH, PYTHONHOME and friends, which point at bundled copies and break them.
fn host(program: impl AsRef<std::ffi::OsStr>) -> Command {
    let mut c = Command::new(program);
    if let Some(appdir) = std::env::var_os("APPDIR").filter(|a| !a.is_empty()) {
        let appdir = appdir.to_string_lossy().into_owned();
        for (k, v) in std::env::vars_os() {
            let v = v.to_string_lossy();
            if !v.contains(&appdir) {
                continue;
            }
            if k == "PATH" || k == "XDG_DATA_DIRS" {
                let kept: Vec<&str> = v.split(':').filter(|e| !e.is_empty() && !e.contains(&appdir)).collect();
                c.env(&k, kept.join(":"));
            } else {
                c.env_remove(&k);
            }
        }
        for k in ["PYTHONHOME", "PYTHONPATH", "PYTHONDONTWRITEBYTECODE", "PERLLIB", "APPDIR", "APPIMAGE", "OWD", "ARGV0"] {
            c.env_remove(k);
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW: no console flashing up for yggdrasil.exe
    }
    c
}

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

/// Resolve our folders. `bin` is the yggdrasil shipped in the AppImage: we run it as the user straight from there,
/// and copy it out fresh only for root, who cannot read inside the user's FUSE mount.
fn paths(app: &AppHandle) -> Result<Paths, String> {
    let res = app.path().resource_dir().map_err(err)?;
    let p = Paths {
        bin: res.join(format!("yggdrasil{}", std::env::consts::EXE_SUFFIX)),
        res,
        cfg: app.path().app_config_dir().map_err(err)?,
        data: app.path().app_data_dir().map_err(err)?,
    };
    fs::create_dir_all(&p.cfg).map_err(err)?;
    fs::create_dir_all(&p.data).map_err(err)?;
    if !p.bin.is_file() {
        return Err("The bundled yggdrasil is missing".into());
    }
    Ok(p)
}

/// Write a file only the user can read (the config holds the node's private key).
#[cfg(windows)]
fn write_private(path: &Path, data: &str) -> Result<(), String> {
    fs::write(path, data).map_err(err) // %APPDATA% is already private to the user
}

#[cfg(unix)]
fn write_private(path: &Path, data: &str) -> Result<(), String> {
    use std::os::unix::fs::OpenOptionsExt;
    let mut f = fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(path).map_err(err)?;
    f.set_permissions(fs::Permissions::from_mode(0o600)).map_err(err)?; // files made before with wider modes
    f.write_all(data.as_bytes()).map_err(err)
}

fn genconf(p: &Paths) -> Result<Value, String> {
    let out = host(&p.bin).args(["-genconf", "-json"]).output().map_err(err)?;
    serde_json::from_slice(&out.stdout).map_err(|e| format!("Could not create identity: {e}"))
}

/// The user's yggdrasil config and GUI settings, created on first run.
fn load(app: &AppHandle) -> Result<(Paths, Value, Settings), String> {
    let p = paths(app)?;
    let settings: Settings = fs::read_to_string(p.settings())
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    let conf = match fs::read_to_string(p.conf()) {
        Ok(s) => serde_json::from_str(&s).map_err(|e| format!("{} is not valid JSON: {e}", p.conf().display()))?,
        Err(_) => {
            let c = genconf(&p)?;
            write_private(&p.conf(), &serde_json::to_string_pretty(&c).map_err(err)?)?;
            c
        }
    };
    Ok((p, conf, settings))
}

/// Ask yggdrasil itself whether it accepts this config.
fn validate(p: &Paths, conf: &Value) -> Result<(), String> {
    if !conf.is_object() {
        return Err("Config must be a JSON object".into());
    }
    let tmp = p.cfg.join(".check.conf");
    write_private(&tmp, &conf.to_string())?;
    let out = host(&p.bin).args(["-normaliseconf", "-json", "-useconffile"]).arg(&tmp).output();
    let _ = fs::remove_file(&tmp);
    let out = out.map_err(err)?;
    if out.status.success() {
        return Ok(());
    }
    let msg = String::from_utf8_lossy(&out.stderr);
    let line = msg.lines().find(|l| !l.trim().is_empty()).unwrap_or("Invalid configuration");
    Err(format!("Yggdrasil rejected this configuration: {}", line.trim_start_matches("panic: ")))
}

/// Reachable public peers, fastest first and one per host (TLS preferred on ties).
/// Each line of the list is "uri<TAB>region"; returns (ms, uri, region).
fn probe(list: &str) -> Vec<(u128, String, String)> {
    let (tx, rx) = std::sync::mpsc::channel();
    for (u, region) in list.lines().filter_map(|l| {
        let mut f = l.trim().split('\t');
        let uri = f.next()?.to_string();
        let region = f.next().unwrap_or("").to_string();
        (uri.starts_with("tls://") || uri.starts_with("tcp://")).then_some((uri, region))
    }) {
        let tx = tx.clone();
        std::thread::spawn(move || {
            let r = (|| {
                let url = Url::parse(&u).ok()?;
                let addr = *url.socket_addrs(|| None).ok()?.first()?; // DNS: no timeout of its own
                let t = Instant::now();
                TcpStream::connect_timeout(&addr, Duration::from_millis(1500)).ok()?;
                Some((t.elapsed(), url.host_str()?.to_string(), u, region))
            })();
            let _ = tx.send(r);
        });
    }
    drop(tx);
    // collect until every thread answered or the deadline passed; late (hung DNS) threads are ignored
    let deadline = Instant::now() + Duration::from_millis(2500);
    let mut ok = Vec::new();
    while let Ok(r) = rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
        ok.extend(r);
    }
    ok.sort_by(|a, b| a.0.cmp(&b.0).then(b.2.starts_with("tls").cmp(&a.2.starts_with("tls"))));
    let mut hosts = Vec::new();
    let mut out = Vec::new();
    for (t, host, uri, region) in ok {
        if !hosts.contains(&host) {
            hosts.push(host);
            out.push((t.as_millis(), uri, region));
        }
    }
    out
}

fn peer_list(p: &Paths) -> String {
    fs::read_to_string(p.res.join("peers.txt")).unwrap_or_default()
}

/// The config yggdrasil actually runs with: the user's config plus auto peers,
/// and our admin socket unless the user chose one. Returns the admin endpoint.
fn runtime(conf: &mut Value, auto: Vec<String>, root: bool) -> String {
    let mut peers: Vec<Value> = conf["Peers"].as_array().cloned().unwrap_or_default();
    for u in auto {
        if !peers.iter().any(|p| p == &u) {
            peers.push(json!(u));
        }
    }
    conf["Peers"] = json!(peers);
    let admin = conf["AdminListen"].as_str().unwrap_or("").trim().to_string();
    // a node running as root only gets our socket in /run: anyone can grab a tcp port first and fake the replies,
    // and yggdrasil deletes whatever file sits at a unix path it is told to use.
    // the admin API has no password, so even as the user tcp:// never listens beyond this machine
    let open_tcp = admin.starts_with("tcp://") && !local_tcp(&admin);
    let admin = if admin.is_empty() || open_tcp || root { DEFAULT_ADMIN.to_string() } else { admin };
    conf["AdminListen"] = json!(admin);
    admin
}

fn local_tcp(ep: &str) -> bool {
    ["tcp://localhost:", "tcp://127.0.0.1:", "tcp://[::1]:"].iter().any(|p| ep.starts_with(p))
}

fn has_links(conf: &Value) -> bool {
    let non_empty = |k: &str| match &conf[k] {
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
        _ => false,
    };
    ["Peers", "InterfacePeers", "MulticastInterfaces", "Listen"].iter().any(|k| non_empty(k))
}

fn exchange(mut s: impl Read + Write, msg: &str) -> Option<String> {
    s.write_all(msg.as_bytes()).ok()?;
    let mut buf = String::new();
    s.take(1 << 20).read_to_string(&mut buf).ok()?;
    Some(buf)
}

fn admin_call(endpoint: &str, request: &str, arguments: Value) -> Result<Value, String> {
    let msg = json!({ "request": request, "arguments": arguments, "keepalive": false }).to_string();
    let t = Some(Duration::from_secs(2));
    let down = || DOWN.to_string();
    let buf = match endpoint.strip_prefix("unix://") {
        #[cfg(unix)]
        Some(path) => {
            let s = UnixStream::connect(path).map_err(|_| down())?;
            s.set_read_timeout(t).map_err(err)?;
            exchange(s, &msg)
        }
        _ => {
        let addr = *Url::parse(endpoint).map_err(err)?.socket_addrs(|| None).map_err(err)?.first().ok_or_else(down)?;
        let s = TcpStream::connect_timeout(&addr, Duration::from_secs(1)).map_err(|_| down())?;
        s.set_read_timeout(t).map_err(err)?;
        exchange(s, &msg)
        }
    }
    .ok_or_else(down)?;
    let v: Value = serde_json::from_str(&buf).map_err(err)?;
    if v["status"] == "success" {
        Ok(v["response"].clone())
    } else {
        Err(v["error"].as_str().unwrap_or("Yggdrasil refused the request").to_string())
    }
}

fn admin(endpoint: &str, request: &str) -> Option<Value> {
    admin_call(endpoint, request, json!({})).ok()
}

/// Public nodes you can reach right now, fastest first.
#[tauri::command]
async fn public_peers(app: AppHandle) -> Result<Value, String> {
    let list = probe(&peer_list(&paths(&app)?));
    Ok(json!(list.into_iter().map(|(ms, uri, region)| json!({ "uri": uri, "region": region, "ms": ms })).collect::<Vec<_>>()))
}

/// Peer with a node (or stop): saved in Peers so it sticks, and applied live if the node runs.
#[tauri::command]
async fn peer_action(app: AppHandle, daemon: State<'_, Mutex<Daemon>>, uri: String, add: bool) -> Result<(), String> {
    Url::parse(&uri).map_err(|_| format!("Not a peer address: {uri}"))?;
    let guard = conf_lock();
    let (p, mut conf, _) = load(&app)?;
    let mut peers: Vec<Value> = conf["Peers"].as_array().cloned().unwrap_or_default();
    peers.retain(|x| x != &uri);
    if add {
        peers.push(json!(uri));
    }
    conf["Peers"] = json!(peers);
    write_private(&p.conf(), &serde_json::to_string_pretty(&conf).map_err(err)?)?;
    drop(guard);

    let ep = endpoint(&app, &daemon);
    match admin_call(&ep, if add { "addPeer" } else { "removePeer" }, json!({ "uri": uri })) {
        Err(e) if e == DOWN || (!add && e == "peer is not configured") => Ok(()), // saved; applies next connect
        r => r.map(|_| ()),
    }
}

#[tauri::command]
async fn get_config(app: AppHandle) -> Result<Value, String> {
    let (_, conf, s) = { let _g = conf_lock(); load(&app)? };
    Ok(json!({ "config": conf, "auto_peers": s.auto_peers, "system_vpn": s.system_vpn, "nm": nm_available(), "os": std::env::consts::OS }))
}

#[tauri::command]
async fn save_config(app: AppHandle, config: Value, auto_peers: bool, system_vpn: bool) -> Result<(), String> {
    let p = paths(&app)?;
    validate(&p, &config)?;
    let _g = conf_lock();
    let was = load(&app)?.2.system_vpn;
    write_private(&p.conf(), &serde_json::to_string_pretty(&config).map_err(err)?)?;
    if was && !system_vpn && Path::new(NM_NAME).exists() {
        nm_uninstall()?; // cancelled: config is saved, the VPN stays as it was
    }
    let s = Settings { auto_peers, system_vpn };
    write_private(&p.settings(), &serde_json::to_string_pretty(&s).map_err(err)?)
}

// ---- NetworkManager integration ----

fn nmcli(args: &[&str]) -> Result<String, String> {
    let out = host("nmcli").args(args).output().map_err(|e| format!("nmcli: {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().trim_start_matches("Error: ").to_string())
    }
}

/// NetworkManager runs, and the plugin's python3 + GObject are there.
fn nm_available() -> bool {
    cfg!(target_os = "linux")
        && nmcli(&["-t", "-f", "RUNNING", "general"]).is_ok_and(|s| s.trim() == "running")
        && host("python3").args(["-c", "from gi.repository import Gio"]).output().is_ok_and(|o| o.status.success())
}

const NM_FILES: [&str; 3] = ["nm-yggdrasil-service", "nm-yggdrasil-service.name", "nm-yggdrasil-service.conf"];

/// The installed system files match the ones this AppImage ships.
fn nm_installed(p: &Paths) -> bool {
    let same = |a: &Path, b: &Path| fs::read(a).ok().is_some_and(|x| fs::read(b).ok().is_some_and(|y| x == y));
    let nm = p.res.join("nm");
    same(&nm.join(NM_FILES[0]), &Path::new(NM_LIB).join(NM_FILES[0]))
        && same(&nm.join(NM_FILES[1]), Path::new(NM_NAME))
        && same(&nm.join(NM_FILES[2]), Path::new(NM_DBUS))
        && same(&p.bin, &Path::new(NM_LIB).join("yggdrasil"))
}

fn pkexec_script(script: &str, args: &[&std::ffi::OsStr]) -> Result<(), String> {
    let out = host("pkexec")
        .args(["/bin/sh", "-c", script, "sh"])
        .args(args)
        .output()
        .map_err(|e| format!("Could not ask for permission (is pkexec installed?): {e}"))?;
    match out.status.code() {
        Some(0) => Ok(()),
        Some(126) | Some(127) => Err("Permission was not granted".into()),
        _ => Err(format!("Setup failed: {}", String::from_utf8_lossy(&out.stderr).trim())),
    }
}

fn nm_install(p: &Paths) -> Result<(), String> {
    let stage = p.data.join("nm");
    fs::create_dir_all(&stage).map_err(err)?;
    for f in NM_FILES {
        fs::copy(p.res.join("nm").join(f), stage.join(f)).map_err(err)?;
    }
    fs::copy(&p.bin, stage.join("yggdrasil")).map_err(err)?;
    // checksums from the read-only AppImage, not from the user-writable copies
    let mut sums = format!("{}  yggdrasil\n", sha256(&p.bin)?);
    for f in NM_FILES {
        sums += &format!("{}  {f}\n", sha256(&p.res.join("nm").join(f))?);
    }
    pkexec_script(INSTALL_SCRIPT, &[stage.as_os_str(), sums.as_ref()])
}

fn sha256(f: &Path) -> Result<String, String> {
    let out = host("sha256sum").arg(f).output().map_err(|e| format!("sha256sum: {e}"))?;
    let sum = String::from_utf8_lossy(&out.stdout).split(' ').next().unwrap_or("").to_string();
    if !out.status.success() || sum.len() != 64 {
        return Err(format!("Could not checksum {}", f.display()));
    }
    Ok(sum)
}

fn nm_uninstall() -> Result<(), String> {
    pkexec_script(UNINSTALL_SCRIPT, &[])?; // stops the VPN too; refused permission changes nothing
    let _ = nmcli(&["connection", "delete", NM_CONN]);
    Ok(())
}

fn nm_ensure_connection() -> Result<(), String> {
    let list = nmcli(&["-t", "-f", "NAME,TYPE", "connection", "show"])?;
    if list.lines().any(|l| l == format!("{NM_CONN}:vpn")) {
        return Ok(());
    }
    let user = std::env::var("USER").map_err(|_| "Unknown user".to_string())?;
    let owner = format!("user:{user}");
    nmcli(&[
        "connection", "add", "type", "vpn", "con-name", NM_CONN,
        "vpn.service-type", NM_SERVICE, "vpn.data", "managed-by=yggdrasil-gui",
        "connection.permissions", &owner, "connection.autoconnect", "no",
        "ipv4.method", "disabled", "ipv6.method", "auto",
    ])
    .map(|_| ())
    .map_err(|e| format!("Could not add the VPN to network settings: {e}"))
}

fn endpoint(app: &AppHandle, daemon: &State<'_, Mutex<Daemon>>) -> String {
    let a = daemon.lock().unwrap().admin.clone();
    if !a.is_empty() {
        return a;
    }
    // not started by this app run (e.g. switched on from system settings): use the last run's socket
    app.path()
        .app_config_dir()
        .ok()
        .and_then(|d| fs::read_to_string(d.join("run.conf")).ok())
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .and_then(|c| c["AdminListen"].as_str().map(String::from))
        .unwrap_or_else(|| DEFAULT_ADMIN.to_string())
}

#[tauri::command]
async fn new_private_key(app: AppHandle) -> Result<Value, String> {
    Ok(genconf(&paths(&app)?)?["PrivateKey"].clone())
}

#[tauri::command]
async fn connect(app: AppHandle, daemon: State<'_, Mutex<Daemon>>) -> Result<(), String> {
    if daemon.lock().unwrap().child.is_some() {
        return Ok(());
    }
    let (p, mut conf, settings) = { let _g = conf_lock(); load(&app)? };
    // without a TUN interface yggdrasil needs no root, and NetworkManager has nothing to manage
    let tun = conf["IfName"] != "none";
    let nm = settings.system_vpn && tun && nm_available();
    let auto = if settings.auto_peers {
        probe(&peer_list(&p)).into_iter().take(AUTO_PEERS).map(|x| x.1).collect()
    } else {
        vec![]
    };
    #[allow(unused_mut)]
    let mut admin = runtime(&mut conf, auto, tun);
    // root reads the key itself, with the user's permissions, into /run (see ROOT_SCRIPT)
    #[cfg(unix)]
    let key = match conf["PrivateKeyPath"].as_str() {
        Some(k) if tun && !nm && !k.is_empty() => {
            let k = k.to_string();
            conf["PrivateKeyPath"] = json!("/run/yggdrasil-gui/key.pem");
            k
        }
        _ => String::new(),
    };
    #[cfg(unix)]
    if !tun && admin == DEFAULT_ADMIN {
        let dir = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).unwrap_or_else(|| p.data.clone());
        admin = format!("unix://{}", dir.join("yggdrasil-gui.sock").display()); // /run is root-only
        conf["AdminListen"] = json!(admin);
    }
    if !has_links(&conf) {
        return Err("No reachable peers found. Check your internet connection or add a peer in Settings.".into());
    }
    let run_conf = p.cfg.join("run.conf");
    write_private(&run_conf, &serde_json::to_string_pretty(&conf).map_err(err)?)?;
    let log = fs::File::create(p.data.join("yggdrasil.log")).map_err(err)?;

    let child = if nm {
        if !nm_installed(&p) {
            nm_install(&p)?;
        }
        nm_ensure_connection()?;
        // no password needed: activating your own connection is allowed by NetworkManager's policy
        host("/bin/sh")
            .args(["-c", NM_UP, "sh", NM_CONN])
            .stdin(Stdio::null())
            .stdout(log.try_clone().map_err(err)?)
            .stderr(log)
            .spawn()
            .map_err(|e| format!("nmcli: {e}"))?
    } else {
        #[cfg(windows)]
        {
            // the whole app runs as administrator (see windows-app-manifest.xml), as Wintun requires
            host(&p.bin)
                .arg("-useconffile")
                .arg(&run_conf)
                .stdin(Stdio::null())
                .stdout(log.try_clone().map_err(err)?)
                .stderr(log)
                .spawn()
                .map_err(|e| format!("Could not start yggdrasil: {e}"))?
        }
        #[cfg(unix)]
        {
        let uid = fs::metadata(&p.cfg).map_err(err)?.uid().to_string();
        let sock = admin.strip_prefix("unix://").unwrap_or("");
        // same arguments either way: `pkexec /bin/sh …` as root, or `env /bin/sh …` as the user
        let mut cmd = if tun { host("pkexec") } else { host("/usr/bin/env") };
        let (bin, sum) = if tun {
            // a fresh copy for root to check and run; an old one would never match the checksum
            let staged = p.data.join("yggdrasil");
            fs::copy(&p.bin, &staged).map_err(|e| format!("Could not prepare yggdrasil: {e}"))?;
            (staged, sha256(&p.bin)?)
        } else {
            (p.bin.clone(), String::new())
        };
        cmd.args(["/bin/sh", "-c", ROOT_SCRIPT, "sh"])
            .arg(&bin)
            .arg(&run_conf)
            .args([sock, &uid, &sum, &key])
            .stdin(Stdio::piped())
            .stdout(log.try_clone().map_err(err)?)
            .stderr(log)
            .spawn()
            .map_err(|e| format!("Could not start yggdrasil (is pkexec installed?): {e}"))?
        }
    };
    *daemon.lock().unwrap() = Daemon { child: Some(child), nm, error: None, admin };
    Ok(())
}

#[tauri::command]
async fn disconnect(daemon: State<'_, Mutex<Daemon>>) -> Result<(), String> {
    stop(&daemon);
    Ok(())
}

/// Stop the node however it was started: our root script, a pending activation, or the system VPN.
fn stop(daemon: &Mutex<Daemon>) {
    let child = daemon.lock().unwrap().child.take();
    if let Some(mut c) = child {
        drop(c.stdin.take()); // EOF tells the root script to stop yggdrasil
        // a pending `nmcli up`; on Windows yggdrasil itself.
        // shortcut: on Windows a crash of the app leaves yggdrasil running; a job object would tie them together
        if daemon.lock().unwrap().nm || cfg!(windows) {
            let _ = c.kill();
        }
        let _ = c.wait();
    }
    if Path::new(NM_NAME).exists() {
        let _ = nmcli(&["connection", "down", NM_CONN]); // also when switched on from system settings
    }
}

fn show_window(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
    }
}

/// Closing the window keeps the app (and the node) running in the tray; the tray menu quits for real.
fn tray(app: &tauri::App) -> tauri::Result<()> {
    let open = MenuItem::with_id(app, "open", "Open Yggdrasil", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Quit and turn off VPN", true, None::<&str>)?;
    TrayIconBuilder::with_id("main")
        .icon(app.default_window_icon().cloned().expect("bundle has an icon"))
        .tooltip("Yggdrasil")
        .menu(&Menu::with_items(app, &[&open, &quit])?)
        .on_menu_event(|app, e| match e.id.as_ref() {
            "open" => show_window(app),
            "quit" => {
                let app = app.clone();
                std::thread::spawn(move || {
                    stop(&app.state::<Mutex<Daemon>>());
                    app.exit(0);
                });
            }
            _ => {}
        })
        .on_tray_icon_event(|t, e| {
            // Linux tray hosts usually only show the menu; elsewhere a left click opens the window
            if let TrayIconEvent::Click { button: MouseButton::Left, .. } = e {
                show_window(t.app_handle());
            }
        })
        .build(app)?;
    Ok(())
}

#[tauri::command]
async fn status(app: AppHandle, daemon: State<'_, Mutex<Daemon>>) -> Result<Value, String> {
    let ep = endpoint(&app, &daemon);
    let (busy, nm, error) = {
        let mut d = daemon.lock().unwrap();
        if let Some(Ok(Some(st))) = d.child.as_mut().map(|c| c.try_wait()) {
            d.child = None;
            if !st.success() {
                d.error = Some(match st.code() {
                    Some(126) | Some(127) if !d.nm => "Permission was not granted".to_string(),
                    _ => match last_log_line(&app) {
                        Some(l) if l.contains("was not installed") => {
                            "NetworkManager hasn't loaded the Yggdrasil VPN yet. Restart your computer (or NetworkManager) and connect again".into()
                        }
                        l => l.unwrap_or_else(|| "Yggdrasil stopped unexpectedly".into()),
                    },
                });
            }
        }
        (d.child.is_some(), d.nm, d.error.take())
    };
    let me = admin(&ep, "getSelf");
    let running = busy || me.is_some();
    Ok(json!({
        "running": running,
        "nm": nm || Path::new(NM_NAME).exists(),
        "error": error,
        // no password prompt to wait for when the endpoint is tcp (Windows, or a node running as the user)
        "socket": ep.strip_prefix("unix://").is_none_or(|s| Path::new(s).exists()),
        "self": me,
        "peers": if running { admin(&ep, "getPeers") } else { None },
        "tun": if running { admin(&ep, "getTUN") } else { None },
    }))
}

fn last_log_line(app: &AppHandle) -> Option<String> {
    let log = fs::read_to_string(app.path().app_data_dir().ok()?.join("yggdrasil.log")).ok()?;
    let line = log.lines().rev().find(|l| !l.trim().is_empty())?;
    Some(line.trim().trim_start_matches("Error: ").to_string())
}

fn main() {
    // WebKit's DMA-BUF renderer aborts the app where libGLESv2 is missing. The AppImage can't carry
    // that library: it must match the system's graphics driver, or the window stays black.
    #[cfg(target_os = "linux")]
    if std::env::var_os("WEBKIT_DISABLE_DMABUF_RENDERER").is_none() {
        std::env::set_var("WEBKIT_DISABLE_DMABUF_RENDERER", "1");
    }
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _, _| show_window(app)))
        .manage(Mutex::new(Daemon::default()))
        .setup(|app| Ok(tray(app)?))
        .on_window_event(|w, e| {
            if let WindowEvent::CloseRequested { api, .. } = e {
                api.prevent_close();
                let _ = w.hide();
            }
        })
        .invoke_handler(tauri::generate_handler![connect, disconnect, status, get_config, save_config, new_private_key, public_peers, peer_action])
        .run(tauri::generate_context!())
        .expect("error while running Yggdrasil GUI");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runtime_adds_auto_peers_and_default_admin() {
        let mut c = json!({ "PrivateKey": "k", "Peers": ["tls://a:1"], "IfName": "none" });
        assert_eq!(runtime(&mut c, vec!["tls://a:1".into(), "tcp://b:2".into()], false), DEFAULT_ADMIN);
        assert_eq!(c["Peers"], json!(["tls://a:1", "tcp://b:2"]));
        assert_eq!(c["IfName"], "none"); // user settings untouched
        let mut c = json!({ "AdminListen": "tcp://localhost:9001" });
        assert_eq!(runtime(&mut c, vec![], false), "tcp://localhost:9001");
        assert!(!has_links(&c));
        // a node running as root never takes its admin endpoint from the config
        for ep in ["unix:///etc/shadow", "tcp://localhost:9001"] {
            let mut c = json!({ "AdminListen": ep });
            assert_eq!(runtime(&mut c, vec![], true), DEFAULT_ADMIN);
            assert_eq!(c["AdminListen"], DEFAULT_ADMIN);
        }
        let mut c = json!({ "AdminListen": "unix:///tmp/x.sock" });
        assert_eq!(runtime(&mut c, vec![], false), "unix:///tmp/x.sock");
        // no password on the admin API: never reachable from the network
        for open in ["tcp://0.0.0.0:9001", "tcp://[::]:9001", "tcp://192.168.1.2:9001"] {
            for nm in [true, false] {
                let mut c = json!({ "AdminListen": open });
                assert_eq!(runtime(&mut c, vec![], nm), DEFAULT_ADMIN, "{open}");
            }
        }
    }

    #[test]
    fn system_vpn_is_on_by_default() {
        assert!(Settings::default().system_vpn);
        assert!(serde_json::from_str::<Settings>(r#"{"auto_peers":false}"#).unwrap().system_vpn); // older settings files
    }

    #[test]
    fn admin_reply_is_capped() {
        struct Endless;
        impl Read for Endless {
            fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> { b.fill(b'a'); Ok(b.len()) }
        }
        impl Write for Endless {
            fn write(&mut self, b: &[u8]) -> std::io::Result<usize> { Ok(b.len()) }
            fn flush(&mut self) -> std::io::Result<()> { Ok(()) }
        }
        assert_eq!(exchange(Endless, "{}").unwrap().len(), 1 << 20);
    }

    #[test]
    #[cfg(unix)]
    fn root_script_runs_only_the_shipped_binary() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = std::env::temp_dir().join(format!("ygg-gui-sum-{}", std::process::id()));
        let run = dir.join("run");
        fs::create_dir_all(&dir).unwrap();
        let exe = |f: &Path, body: &str| {
            fs::write(f, body).unwrap();
            fs::set_permissions(f, fs::Permissions::from_mode(0o755)).unwrap();
        };
        // not root here: a setpriv that only drops its options, and /run moved into the temp dir
        exe(&dir.join("setpriv"), "#!/bin/sh\nwhile [ \"${1#-}\" != \"$1\" ]; do shift; done\nexec \"$@\"\n");
        let bin = dir.join("yggdrasil");
        exe(&bin, &format!("#!/bin/sh\ncp \"$2\" {}/ran\n", dir.display()));
        fs::write(dir.join("conf"), "conf").unwrap();
        let script = ROOT_SCRIPT.replace("/run/yggdrasil-gui", run.to_str().unwrap());
        let path = format!("{}:{}", dir.display(), std::env::var("PATH").unwrap());
        let uid = fs::metadata(&dir).unwrap().uid().to_string();
        let go = |sum: &str| {
            let mut c = Command::new("sh")
                .args(["-c", &script, "sh"])
                .arg(&bin)
                .arg(dir.join("conf"))
                .args(["", &uid, sum, ""])
                .env("PATH", &path)
                .stdin(Stdio::piped()) // the app stays open
                .spawn()
                .unwrap();
            let t = Instant::now();
            while c.try_wait().unwrap().is_none() && !dir.join("ran").exists() && t.elapsed() < Duration::from_secs(3) {
                std::thread::sleep(Duration::from_millis(20));
            }
            drop(c.stdin.take());
            c.wait().unwrap()
        };
        assert_eq!(go(&"0".repeat(64)).code(), Some(3), "a swapped binary must not run");
        assert!(!dir.join("ran").exists());
        go(&sha256(&bin).unwrap());
        assert_eq!(fs::read_to_string(dir.join("ran")).unwrap(), "conf", "runs the root-side copies");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    #[cfg(unix)]
    fn write_private_is_never_readable_by_others() {
        let f = std::env::temp_dir().join(format!("ygg-gui-test-{}", std::process::id()));
        fs::write(&f, "old").unwrap();
        fs::set_permissions(&f, fs::Permissions::from_mode(0o644)).unwrap();
        write_private(&f, "key").unwrap();
        assert_eq!(fs::metadata(&f).unwrap().mode() & 0o777, 0o600);
        assert_eq!(fs::read_to_string(&f).unwrap(), "key");
        fs::remove_file(&f).unwrap();
    }

    #[test]
    #[cfg(unix)]
    fn root_script_stops_node_when_app_closes() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = std::env::temp_dir().join(format!("ygg-gui-root-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let bin = dir.join("fake-yggdrasil");
        fs::write(&bin, "#!/bin/sh\nexec sleep 30\n").unwrap();
        fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).unwrap();
        let mut c = Command::new("sh")
            .args(["-c", ROOT_SCRIPT, "sh"])
            .arg(&bin)
            .args(["conf", "", "0"])
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        std::thread::sleep(Duration::from_millis(500));
        assert!(c.try_wait().unwrap().is_none(), "node must keep running while the app is open");
        drop(c.stdin.take());
        let t = Instant::now();
        while c.try_wait().unwrap().is_none() {
            assert!(t.elapsed() < Duration::from_secs(3), "node kept running after the app closed");
            std::thread::sleep(Duration::from_millis(50));
        }
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    #[cfg(unix)]
    fn host_strips_appimage_env() {
        std::env::set_var("APPDIR", "/tmp/.mount_X");
        std::env::set_var("PYTHONHOME", "/tmp/.mount_X/usr/");
        std::env::set_var("LD_LIBRARY_PATH", "/tmp/.mount_X/usr/lib/");
        std::env::set_var("PATH", "/tmp/.mount_X/usr/bin/:/usr/bin:/bin");
        let out = host("sh").args(["-c", "echo \"$PYTHONHOME|$LD_LIBRARY_PATH|$PATH|$APPDIR\""]).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "||/usr/bin:/bin|");
    }

    #[test]
    fn probe_skips_unreachable_and_non_tcp() {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let list = format!("quic://127.0.0.1:{port}\tx/y\ntcp://127.0.0.1:1\ntls://127.0.0.1:{port}\teurope/germany\ntcp://127.0.0.1:{port}\teurope/germany\n");
        // same host twice -> one entry; port 1 refused; quic ignored
        let got = probe(&list);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].2, "europe/germany");
    }
}
