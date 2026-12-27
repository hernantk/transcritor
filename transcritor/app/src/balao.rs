//! Aviso pequeno na parte de baixo da tela durante o ditado. Nunca recebe o foco nem cliques, para nao
//! atrapalhar o programa em que o texto vai entrar. Por isso e uma janela propria do Windows, sem o Slint.

use std::sync::mpsc::channel;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::WindowsAndMessaging::*;

const CLASSE: PCWSTR = w!("TranscritorBalao");
const MSG_MUDOU: u32 = WM_APP + 1;
const FUNDO: COLORREF = COLORREF(0x0020_2020);
const LETRA: COLORREF = COLORREF(0x00FF_FFFF);
/// COLORREF e 0x00BBGGRR: vermelho.
const GRAVANDO: COLORREF = COLORREF(0x0040_40F0);

#[derive(Clone, Default)]
struct Conteudo {
    /// Vazio = escondido.
    texto: String,
    gravando: bool,
    some_em: Option<Duration>,
}

static CONTEUDO: Mutex<Conteudo> = Mutex::new(Conteudo { texto: String::new(), gravando: false, some_em: None });
static JANELA: OnceLock<isize> = OnceLock::new();

pub fn ouvindo() {
    mudar(Conteudo { texto: "Ouvindo…".into(), gravando: true, some_em: None });
}

/// Fica na tela ate o proximo aviso.
pub fn fixo(texto: &str) {
    mudar(Conteudo { texto: texto.into(), ..Default::default() });
}

pub fn passageiro(texto: &str) {
    mudar(Conteudo { texto: texto.into(), gravando: false, some_em: Some(Duration::from_millis(3500)) });
}

pub fn esconder() {
    mudar(Conteudo::default());
}

fn mudar(c: Conteudo) {
    *CONTEUDO.lock().unwrap() = c;
    let h = *JANELA.get_or_init(criar);
    if h != 0 {
        // SAFETY: a janela vive ate o fim do programa.
        let _ = unsafe { PostMessageW(Some(HWND(h as *mut _)), MSG_MUDOU, WPARAM(0), LPARAM(0)) };
    }
}

fn criar() -> isize {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        // SAFETY: laco de mensagens padrao, todo nesta thread.
        unsafe {
            let inst = GetModuleHandleW(None).map(|m| HINSTANCE(m.0)).unwrap_or_default();
            let c = WNDCLASSW { lpfnWndProc: Some(tratar), hInstance: inst, lpszClassName: CLASSE, ..Default::default() };
            RegisterClassW(&c);
            let estilo = WS_EX_NOACTIVATE | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_LAYERED | WS_EX_TRANSPARENT;
            let h = CreateWindowExW(estilo, CLASSE, None, WS_POPUP, 0, 0, 0, 0, None, None, Some(inst), None);
            if let Ok(h) = h {
                let _ = SetLayeredWindowAttributes(h, COLORREF(0), 240, LWA_ALPHA);
            }
            let _ = tx.send(h.map(|h| h.0 as isize).unwrap_or(0));
            let mut m = MSG::default();
            while GetMessageW(&mut m, None, 0, 0).as_bool() {
                DispatchMessageW(&m);
            }
        }
    });
    rx.recv().unwrap_or(0)
}

unsafe extern "system" fn tratar(h: HWND, m: u32, wp: WPARAM, l: LPARAM) -> LRESULT {
    match m {
        MSG_MUDOU => {
            let _ = KillTimer(Some(h), 1);
            let c = CONTEUDO.lock().unwrap().clone();
            if c.texto.is_empty() {
                let _ = ShowWindow(h, SW_HIDE);
                return LRESULT(0);
            }
            posicionar(h, &c);
            if let Some(t) = c.some_em {
                SetTimer(Some(h), 1, t.as_millis() as u32, None);
            }
            LRESULT(0)
        }
        WM_TIMER => {
            let _ = KillTimer(Some(h), 1);
            let _ = ShowWindow(h, SW_HIDE);
            LRESULT(0)
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let dc = BeginPaint(h, &mut ps);
            let c = CONTEUDO.lock().unwrap().clone();
            desenhar(h, dc, &c);
            let _ = EndPaint(h, &ps);
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        _ => DefWindowProcW(h, m, wp, l),
    }
}

/// Medidas do balao a partir da altura, que ja vem na escala da tela.
fn margem(altura: i32) -> i32 {
    altura * 9 / 20
}
fn marca(altura: i32, gravando: bool) -> i32 {
    if gravando { altura / 4 + altura / 5 } else { 0 }
}

unsafe fn fonte(altura: i32) -> HFONT {
    CreateFontW(
        -altura * 2 / 5, 0, 0, 0, FW_NORMAL.0 as i32, 0, 0, 0, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS,
        CLEARTYPE_QUALITY, 0, w!("Segoe UI"),
    )
}

/// Centro da parte de baixo do monitor em que o usuario esta.
unsafe fn posicionar(h: HWND, c: &Conteudo) {
    let monitor = MonitorFromWindow(GetForegroundWindow(), MONITOR_DEFAULTTOPRIMARY);
    let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    let _ = GetMonitorInfoW(monitor, &mut mi);
    let (mut dpi, mut _y) = (96u32, 96u32);
    let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut _y);
    let altura = 40 * dpi as i32 / 96;

    let t: Vec<u16> = c.texto.encode_utf16().collect();
    let dc = GetDC(Some(h));
    let f = fonte(altura);
    let antes = SelectObject(dc, f.into());
    let mut tam = SIZE::default();
    let _ = GetTextExtentPoint32W(dc, &t, &mut tam);
    SelectObject(dc, antes);
    let _ = DeleteObject(f.into());
    ReleaseDC(Some(h), dc);

    let area = mi.rcWork;
    let largura = (tam.cx + 2 * margem(altura) + marca(altura, c.gravando)).min(area.right - area.left);
    // A regiao passa a pertencer ao Windows.
    SetWindowRgn(h, Some(CreateRoundRectRgn(0, 0, largura + 1, altura + 1, altura / 2, altura / 2)), true);
    let (x, y) = (area.left + (area.right - area.left - largura) / 2, area.bottom - altura - altura);
    let _ = SetWindowPos(h, Some(HWND_TOPMOST), x, y, largura, altura, SWP_NOACTIVATE | SWP_SHOWWINDOW);
    let _ = InvalidateRect(Some(h), None, false);
}

unsafe fn desenhar(h: HWND, dc: HDC, c: &Conteudo) {
    let mut r = RECT::default();
    let _ = GetClientRect(h, &mut r);
    let altura = r.bottom;
    let fundo = CreateSolidBrush(FUNDO);
    FillRect(dc, &r, fundo);
    let _ = DeleteObject(fundo.into());
    r.left += margem(altura);
    if c.gravando {
        let (lado, pincel) = (altura / 4, CreateSolidBrush(GRAVANDO));
        let (a, b) = (SelectObject(dc, pincel.into()), SelectObject(dc, GetStockObject(NULL_PEN)));
        let y = (altura - lado) / 2;
        let _ = Ellipse(dc, r.left, y, r.left + lado, y + lado);
        SelectObject(dc, a);
        SelectObject(dc, b);
        let _ = DeleteObject(pincel.into());
        r.left += marca(altura, true);
    }
    let f = fonte(altura);
    let antes = SelectObject(dc, f.into());
    SetBkMode(dc, TRANSPARENT);
    SetTextColor(dc, LETRA);
    let mut t: Vec<u16> = c.texto.encode_utf16().collect();
    DrawTextW(dc, &mut t, &mut r, DT_SINGLELINE | DT_VCENTER | DT_LEFT | DT_NOPREFIX);
    SelectObject(dc, antes);
    let _ = DeleteObject(f.into());
}
