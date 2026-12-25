//! Integracao com o Windows: instancia unica, atalho global, area de transferencia e afins.

use std::path::PathBuf;
use std::sync::mpsc::channel;
use std::sync::OnceLock;
use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::System::DataExchange::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE};
use windows::Win32::System::Registry::*;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::{DragQueryFileW, HDROP};
use windows::Win32::UI::WindowsAndMessaging::*;

const CLASSE: PCWSTR = w!("TranscritorMensagens");
const PEDIDO: usize = 0x5452_4e53;
const PEDIDO_SAIR: usize = 0x5452_4e54;
const MSG_ATALHO: u32 = WM_APP + 1;
const CF_TEXTO: u32 = 13;
const CF_ARQUIVOS: u32 = 15;

/// Atalhos oferecidos. Nenhum usa Ctrl+Alt, que no teclado brasileiro equivale ao AltGr.
pub const ATALHOS: &[(&str, u32, u32)] = &[
    ("Ctrl + Shift + F9", MOD_CONTROL.0 | MOD_SHIFT.0, 0x78),
    ("Ctrl + Shift + F10", MOD_CONTROL.0 | MOD_SHIFT.0, 0x79),
    ("Ctrl + Shift + F12", MOD_CONTROL.0 | MOD_SHIFT.0, 0x7B),
    ("Win + Shift + A", MOD_WIN.0 | MOD_SHIFT.0, 0x41),
    ("Win + Shift + Z", MOD_WIN.0 | MOD_SHIFT.0, 0x5A),
    ("Desativado", 0, 0),
];

pub enum Aviso {
    Atalho,
    /// Outra copia do programa foi aberta, talvez com arquivos.
    Abrir(Vec<PathBuf>),
    /// O instalador pediu para fechar.
    Sair,
}

type Receptor = Box<dyn Fn(Aviso) + Send + Sync>;
static RECEPTOR: OnceLock<Receptor> = OnceLock::new();
static JANELA: OnceLock<isize> = OnceLock::new();

fn janela() -> HWND {
    HWND(JANELA.get().copied().unwrap_or(0) as *mut _)
}

/// `true` se esta e a primeira copia do programa. O mutex vale ate o processo terminar.
pub fn primeira_instancia() -> bool {
    // SAFETY: chamada simples; o identificador fica aberto de proposito.
    unsafe {
        let m = CreateMutexW(None, false, w!("Local\\TranscritorInstanciaUnica"));
        let existe = GetLastError() == ERROR_ALREADY_EXISTS;
        std::mem::forget(m);
        !existe
    }
}

/// Entrega os arquivos a copia que ja esta aberta.
pub fn enviar_para_aberta(arquivos: &[PathBuf]) -> bool {
    let nomes: Vec<String> = arquivos.iter().map(|p| p.to_string_lossy().into_owned()).collect();
    let dados = serde_json::to_vec(&nomes).unwrap_or_default();
    // A outra copia pode estar terminando de abrir: tenta por ate 5 segundos.
    for _ in 0..100 {
        // SAFETY: `dados` vive durante a chamada, que e sincrona.
        unsafe {
            if let Ok(h) = FindWindowExW(Some(HWND_MESSAGE), None, CLASSE, None) {
                let mut pid = 0;
                GetWindowThreadProcessId(h, Some(&mut pid));
                let _ = AllowSetForegroundWindow(pid);
                let c = COPYDATASTRUCT { dwData: PEDIDO, cbData: dados.len() as u32, lpData: dados.as_ptr() as *mut _ };
                let r = SendMessageW(h, WM_COPYDATA, Some(WPARAM(0)), Some(LPARAM(&c as *const _ as isize)));
                if r.0 == 1 {
                    return true;
                }
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    false
}

/// Pede para a copia aberta fechar e espera ate 10 s. Usado pelo instalador.
pub fn encerrar_aberta() {
    for _ in 0..200 {
        // SAFETY: mensagem sincrona, sem dados.
        unsafe {
            let Ok(h) = FindWindowExW(Some(HWND_MESSAGE), None, CLASSE, None) else { return };
            let c = COPYDATASTRUCT { dwData: PEDIDO_SAIR, cbData: 0, lpData: std::ptr::null_mut() };
            SendMessageW(h, WM_COPYDATA, Some(WPARAM(0)), Some(LPARAM(&c as *const _ as isize)));
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}

/// Cria a janela invisivel que recebe o atalho global e os pedidos de outras copias.
pub fn iniciar(receptor: Receptor) {
    let _ = RECEPTOR.set(receptor);
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        // SAFETY: laco de mensagens padrao, todo nesta thread.
        unsafe {
            let inst = GetModuleHandleW(None).map(|m| HINSTANCE(m.0)).unwrap_or_default();
            let c = WNDCLASSW { lpfnWndProc: Some(tratar), hInstance: inst, lpszClassName: CLASSE, ..Default::default() };
            RegisterClassW(&c);
            let h = CreateWindowExW(
                WINDOW_EX_STYLE(0), CLASSE, None, WINDOW_STYLE(0), 0, 0, 0, 0, Some(HWND_MESSAGE), None, Some(inst), None,
            );
            let _ = JANELA.set(h.map(|h| h.0 as isize).unwrap_or(0));
            let _ = tx.send(());
            let mut m = MSG::default();
            while GetMessageW(&mut m, None, 0, 0).as_bool() {
                DispatchMessageW(&m);
            }
        }
    });
    let _ = rx.recv();
}

unsafe extern "system" fn tratar(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let avisar = |a| {
        if let Some(r) = RECEPTOR.get() {
            r(a)
        }
    };
    match m {
        WM_HOTKEY => {
            avisar(Aviso::Atalho);
            LRESULT(0)
        }
        MSG_ATALHO => {
            let _ = UnregisterHotKey(Some(h), 1);
            let Some(&(_, mods, tecla)) = ATALHOS.get(w.0) else { return LRESULT(0) };
            let ok = tecla == 0 || RegisterHotKey(Some(h), 1, HOT_KEY_MODIFIERS(mods) | MOD_NOREPEAT, tecla).is_ok();
            LRESULT(ok as isize)
        }
        WM_COPYDATA => {
            let c = &*(l.0 as *const COPYDATASTRUCT);
            if c.dwData == PEDIDO_SAIR {
                avisar(Aviso::Sair);
                return LRESULT(1);
            }
            if c.dwData != PEDIDO || c.lpData.is_null() {
                return LRESULT(0);
            }
            let b = std::slice::from_raw_parts(c.lpData as *const u8, c.cbData as usize);
            let nomes: Vec<String> = serde_json::from_slice(b).unwrap_or_default();
            avisar(Aviso::Abrir(nomes.into_iter().map(PathBuf::from).collect()));
            LRESULT(1)
        }
        _ => DefWindowProcW(h, m, w, l),
    }
}

/// Troca o atalho global. `false` quando a combinacao ja pertence a outro programa.
pub fn definir_atalho(indice: i32) -> bool {
    // SAFETY: envio sincrono para a janela deste processo.
    unsafe { SendMessageW(janela(), MSG_ATALHO, Some(WPARAM(indice.max(0) as usize)), None).0 == 1 }
}

struct AreaAberta;
impl AreaAberta {
    fn nova() -> Option<Self> {
        for _ in 0..20 {
            // SAFETY: fechada em Drop.
            if unsafe { OpenClipboard(Some(janela())) }.is_ok() {
                return Some(AreaAberta);
            }
            std::thread::sleep(std::time::Duration::from_millis(15));
        }
        None
    }
}
impl Drop for AreaAberta {
    fn drop(&mut self) {
        // SAFETY: so existe com a area aberta.
        let _ = unsafe { CloseClipboard() };
    }
}

pub fn copiar_texto(t: &str) -> bool {
    let w: Vec<u16> = t.replace('\n', "\r\n").encode_utf16().chain([0]).collect();
    let Some(_a) = AreaAberta::nova() else { return false };
    // SAFETY: a memoria passa a pertencer ao Windows quando SetClipboardData da certo.
    unsafe {
        if EmptyClipboard().is_err() {
            return false;
        }
        let Ok(m) = GlobalAlloc(GMEM_MOVEABLE, w.len() * 2) else { return false };
        let p = GlobalLock(m) as *mut u16;
        if p.is_null() {
            return false;
        }
        std::ptr::copy_nonoverlapping(w.as_ptr(), p, w.len());
        let _ = GlobalUnlock(m);
        SetClipboardData(CF_TEXTO, Some(HANDLE(m.0))).is_ok()
    }
}

/// Arquivos copiados no Explorador (ou o caminho de um arquivo copiado como texto).
pub fn arquivos_colados() -> Vec<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    let Some(_a) = AreaAberta::nova() else { return Vec::new() };
    // SAFETY: os dados sao lidos com a area de transferencia aberta.
    unsafe {
        if let Ok(h) = GetClipboardData(CF_ARQUIVOS) {
            let d = HDROP(h.0);
            return (0..DragQueryFileW(d, u32::MAX, None))
                .map(|i| {
                    let mut b = vec![0u16; DragQueryFileW(d, i, None) as usize + 1];
                    let n = DragQueryFileW(d, i, Some(&mut b)) as usize;
                    PathBuf::from(std::ffi::OsString::from_wide(&b[..n]))
                })
                .collect();
        }
        if let Ok(h) = GetClipboardData(CF_TEXTO) {
            let g = HGLOBAL(h.0);
            let p = GlobalLock(g) as *const u16;
            if !p.is_null() {
                let s = std::slice::from_raw_parts(p, (GlobalSize(g) / 2).min(32_768));
                let n = s.iter().position(|&c| c == 0).unwrap_or(s.len());
                let t = String::from_utf16_lossy(&s[..n]);
                let _ = GlobalUnlock(g);
                return t
                    .lines()
                    .map(|l| PathBuf::from(l.trim().trim_matches('"')))
                    .filter(|p| p.is_absolute() && p.is_file())
                    .collect();
            }
        }
    }
    Vec::new()
}

/// Janela padrao do Windows para escolher arquivos. Bloqueia: chamar fora da thread da interface.
pub fn escolher_arquivos() -> Vec<PathBuf> {
    use windows::Win32::System::Com::*;
    use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
    use windows::Win32::UI::Shell::*;
    let ext = crate::audio::EXTENSOES.iter().map(|e| format!("*.{e}")).collect::<Vec<_>>().join(";");
    let ext = HSTRING::from(ext);
    // SAFETY: uso padrao de IFileOpenDialog em thread propria.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        (|| -> windows::core::Result<Vec<PathBuf>> {
            let d: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
            d.SetOptions(d.GetOptions()? | FOS_ALLOWMULTISELECT | FOS_FILEMUSTEXIST | FOS_FORCEFILESYSTEM)?;
            d.SetTitle(w!("Escolher áudios"))?;
            d.SetFileTypes(&[
                COMDLG_FILTERSPEC { pszName: w!("Áudios"), pszSpec: PCWSTR(ext.as_ptr()) },
                COMDLG_FILTERSPEC { pszName: w!("Todos os arquivos"), pszSpec: w!("*.*") },
            ])?;
            let dono = GetForegroundWindow();
            d.Show(Some(dono))?;
            let r = d.GetResults()?;
            let mut v = Vec::new();
            for i in 0..r.GetCount()? {
                let p = r.GetItemAt(i)?.GetDisplayName(SIGDN_FILESYSPATH)?;
                v.push(PathBuf::from(p.to_string().unwrap_or_default()));
                CoTaskMemFree(Some(p.0 as *const _));
            }
            Ok(v)
        })()
        .unwrap_or_default()
    }
}

const CHAVE_INICIO: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const NOME_INICIO: PCWSTR = w!("Transcritor");

pub fn tema_escuro() -> bool {
    let (mut v, mut n) = (1u32, 4u32);
    // SAFETY: le um DWORD para uma variavel local.
    let r = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
            w!("AppsUseLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut v as *mut u32 as *mut _),
            Some(&mut n),
        )
    };
    r.is_ok() && v == 0
}

pub fn inicia_com_windows() -> bool {
    // SAFETY: so consulta a existencia do valor.
    unsafe { RegGetValueW(HKEY_CURRENT_USER, CHAVE_INICIO, NOME_INICIO, RRF_RT_REG_SZ, None, None, None).is_ok() }
}

pub fn iniciar_com_windows(ligar: bool) -> bool {
    // SAFETY: grava ou apaga um unico valor do usuario atual.
    unsafe {
        if !ligar {
            return RegDeleteKeyValueW(HKEY_CURRENT_USER, CHAVE_INICIO, NOME_INICIO).is_ok();
        }
        let exe = std::env::current_exe().unwrap_or_default();
        let v: Vec<u16> = format!("\"{}\" --bandeja", exe.display()).encode_utf16().chain([0]).collect();
        RegSetKeyValueW(HKEY_CURRENT_USER, CHAVE_INICIO, NOME_INICIO, REG_SZ.0, Some(v.as_ptr() as *const _), v.len() as u32 * 2)
            .is_ok()
    }
}

/// Pasta Downloads do usuario, mesmo que ele a tenha mudado de lugar.
pub fn pasta_downloads() -> Option<PathBuf> {
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::{FOLDERID_Downloads, SHGetKnownFolderPath, KF_FLAG_DEFAULT};
    // SAFETY: o texto devolvido e copiado e depois liberado.
    unsafe {
        let p = SHGetKnownFolderPath(&FOLDERID_Downloads, KF_FLAG_DEFAULT, None).ok()?;
        let r = p.to_string().ok().map(PathBuf::from);
        CoTaskMemFree(Some(p.0 as *const _));
        r
    }
}

/// `24/12/2026 às 17:53`, no fuso do computador.
pub fn data_local(unix: i64) -> String {
    use windows::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime};
    let t = ((unix.max(0) + 11_644_473_600) * 10_000_000) as u64;
    let f = FILETIME { dwLowDateTime: t as u32, dwHighDateTime: (t >> 32) as u32 };
    let (mut u, mut l) = (SYSTEMTIME::default(), SYSTEMTIME::default());
    // SAFETY: estruturas locais.
    unsafe {
        if FileTimeToSystemTime(&f, &mut u).is_err() || SystemTimeToTzSpecificLocalTime(None, &u, &mut l).is_err() {
            return String::new();
        }
    }
    format!("{:02}/{:02}/{} às {:02}:{:02}", l.wDay, l.wMonth, l.wYear, l.wHour, l.wMinute)
}

pub fn espaco_livre(p: &std::path::Path) -> Option<u64> {
    use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let mut n = 0u64;
    // SAFETY: caminho terminado em zero pela HSTRING.
    unsafe { GetDiskFreeSpaceExW(&HSTRING::from(p), Some(&mut n), None, None).ok()? };
    Some(n)
}
