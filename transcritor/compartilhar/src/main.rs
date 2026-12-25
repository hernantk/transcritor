//! Ponte entre o "Compartilhar" do Windows e o Transcritor.
//!
//! O Windows so mostra nessa lista programas que tem um pacote registrado. Este executavel cuida disso:
//!   Compartilhar.exe --registrar   registra o pacote (instalador, como administrador)
//!   Compartilhar.exe --registrado  sai com 0 se ja esta registrado, para nao pedir administrador a toa
//!   Compartilhar.exe --remover     tira o pacote (desinstalador)
//!   sem argumentos                 aberto pelo Windows com os audios escolhidos
//! Fica separado do Transcritor.exe para o programa principal continuar um programa comum, sem pacote.
#![windows_subsystem = "windows"]

use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use windows::core::{Interface, Result, HSTRING, PCWSTR, PWSTR};
use windows::ApplicationModel::Activation::{ActivationKind, ShareTargetActivatedEventArgs};
use windows::ApplicationModel::{AppInstance, Package};
use windows::ApplicationModel::DataTransfer::ShareTarget::ShareOperation;
use windows::ApplicationModel::DataTransfer::StandardDataFormats;
use windows::Foundation::Uri;
use windows::Management::Deployment::{AddPackageOptions, DeploymentResult, PackageManager};
use windows::Storage::{IStorageItem, NameCollisionOption, StorageFile, StorageFolder};
use windows::Win32::Foundation::{CloseHandle, E_FAIL};
use windows::Win32::System::Threading::*;
use windows::Win32::System::WinRT::{RoInitialize, RO_INIT_MULTITHREADED};
use windows::Win32::System::WindowsProgramming::PROCESS_CREATION_DESKTOP_APP_BREAKAWAY_OVERRIDE;

const PACOTE: &str = "Transcritor.Compartilhar";
/// Igual ao comeco de Version em pacote.xml. So muda quando o pacote mudar.
const VERSAO_DO_PACOTE: [u16; 2] = [1, 0];

fn main() {
    // SAFETY: primeira chamada desta thread.
    let _ = unsafe { RoInitialize(RO_INIT_MULTITHREADED) };
    let r = match std::env::args().nth(1).as_deref() {
        Some("--registrar") => registrar(),
        Some("--registrado") => std::process::exit(if registrado() { 0 } else { 1 }),
        Some("--remover") => remover(),
        _ => receber(),
    };
    if let Err(e) = r {
        anotar(&e);
        std::process::exit(1);
    }
}

/// Este programa nao tem janela: o ultimo erro fica em um arquivo na pasta de dados.
fn anotar(e: &windows::core::Error) {
    let quando = std::env::args().nth(1).unwrap_or_else(|| "receber".into());
    let linha = format!("{quando} {:#010x} {}", e.code().0, e.message());
    eprintln!("{linha}");
    let p = dados_do_programa();
    let _ = std::fs::create_dir_all(&p);
    let _ = std::fs::write(p.join("compartilhar-erro.txt"), linha);
}

fn pasta() -> PathBuf {
    std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_path_buf)).unwrap_or_default()
}

fn largo(s: &OsStr) -> Vec<u16> {
    s.encode_wide().chain([0]).collect()
}

// --- Registro ---------------------------------------------------------------------------------------

fn registrar() -> Result<()> {
    if registrado() {
        return Ok(());
    }
    remover()?;
    let dir = pasta();
    let o = AddPackageOptions::new()?;
    o.SetExternalLocationUri(&uri(&dir)?)?;
    // Sem assinatura, o Windows 11 so aceita se este processo for de administrador. Assinar com certificado proprio
    // tambem pediria administrador, e ainda faria o computador confiar nele.
    o.SetAllowUnsigned(true)?;
    conferir(PackageManager::new()?.AddPackageByUriAsync(&uri(&dir.join("Compartilhar.msix"))?, &o)?.join()?)
}

fn instalados() -> Result<Vec<Package>> {
    // Usuario vazio = o atual.
    let todos = PackageManager::new()?.FindPackagesByUserSecurityId(&HSTRING::new())?;
    Ok(todos.into_iter().filter(|p| p.Id().and_then(|i| i.Name()).is_ok_and(|n| n == PACOTE)).collect())
}

/// `true` se o pacote desta versao ja aponta para esta pasta: evita pedir administrador a cada atualizacao.
fn registrado() -> bool {
    let certo = |p: &Package| -> Result<bool> {
        let v = p.Id()?.Version()?;
        let onde = PathBuf::from(p.EffectiveExternalPath()?.to_os_string());
        Ok([v.Major, v.Minor] == VERSAO_DO_PACOTE && onde.as_os_str().eq_ignore_ascii_case(pasta().as_os_str()))
    };
    instalados().is_ok_and(|v| v.iter().any(|p| certo(p).unwrap_or(false)))
}

fn remover() -> Result<()> {
    let pm = PackageManager::new()?;
    for p in instalados()? {
        conferir(pm.RemovePackageAsync(&p.Id()?.FullName()?)?.join()?)?;
    }
    Ok(())
}

fn conferir(r: DeploymentResult) -> Result<()> {
    let c = r.ExtendedErrorCode()?;
    if c.is_err() {
        return Err(windows::core::Error::new(c, r.ErrorText()?.to_string()));
    }
    Ok(())
}

fn erro(m: &str) -> windows::core::Error {
    windows::core::Error::new(E_FAIL, m)
}

fn uri(p: &Path) -> Result<Uri> {
    Uri::CreateUri(&HSTRING::from(p.as_os_str()))
}

// --- Recebimento ------------------------------------------------------------------------------------

fn receber() -> Result<()> {
    let op = AppInstance::GetActivatedEventArgs().and_then(|a| match a.Kind()? {
        ActivationKind::ShareTarget => a.cast::<ShareTargetActivatedEventArgs>()?.ShareOperation(),
        k => Err(erro(&format!("ativacao {}", k.0))),
    });
    let op = match op {
        Ok(op) => op,
        Err(e) => {
            // Aberto com dois cliques, ou o Windows nao entregou o pedido: mostra o programa.
            anotar(&e);
            return abrir(&[]);
        }
    };
    match copiar(&op).and_then(|v| abrir(&v)) {
        Ok(()) => op.ReportCompleted(),
        Err(e) => {
            let _ = op.ReportError(&"O Transcritor não conseguiu receber este áudio. Salve o arquivo e abra por ele.".into());
            Err(e)
        }
    }
}

fn copiar(op: &ShareOperation) -> Result<Vec<PathBuf>> {
    let dados = op.Data()?;
    if !dados.Contains(&StandardDataFormats::StorageItems()?)? {
        return Err(erro("sem arquivos"));
    }
    let itens = dados.GetStorageItemsAsync()?.join()?;
    let v = guardar(itens, &dados_do_programa().join("recebidos"))?;
    let _ = op.ReportDataRetrieved();
    Ok(v)
}

/// Copia os audios: quem compartilha pode apagar o arquivo dele assim que a janela fecha.
/// O Transcritor apaga estas copias depois de um dia (`config::limpar_recebidos`).
fn guardar(itens: impl IntoIterator<Item = IStorageItem>, recebidos: &Path) -> Result<Vec<PathBuf>> {
    let agora = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let destino = recebidos.join(agora.to_string());
    std::fs::create_dir_all(&destino).map_err(|_| erro("pasta de recebidos"))?;
    let destino = StorageFolder::GetFolderFromPathAsync(&HSTRING::from(destino.as_os_str()))?.join()?;
    let mut v = Vec::new();
    for i in itens {
        let Ok(f) = i.cast::<StorageFile>() else { continue };
        let c = f.CopyOverload(&destino, &f.Name()?, NameCollisionOption::GenerateUniqueName)?.join()?;
        v.push(PathBuf::from(c.Path()?.to_os_string()));
    }
    if v.is_empty() {
        return Err(erro("sem arquivos"));
    }
    Ok(v)
}

fn dados_do_programa() -> PathBuf {
    match std::env::var_os("TRANSCRITOR_DADOS") {
        Some(p) => PathBuf::from(p),
        None => PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap_or_default()).join("Transcritor"),
    }
}

/// Abre o Transcritor fora do pacote, para ele nao ser fechado quando o pacote for atualizado ou removido.
fn abrir(arquivos: &[PathBuf]) -> Result<()> {
    let exe = pasta().parent().map(|p| p.join("Transcritor.exe")).ok_or_else(|| erro("pasta do programa"))?;
    let mut linha = format!("\"{}\"", exe.display());
    for a in arquivos {
        linha += &format!(" \"{}\"", a.display());
    }
    let mut linha = largo(OsStr::new(&linha));
    let politica = PROCESS_CREATION_DESKTOP_APP_BREAKAWAY_OVERRIDE;
    // SAFETY: `lista`, `politica` e `linha` vivem ate o fim da chamada; os identificadores sao fechados.
    unsafe {
        let mut tam = 0;
        let _ = InitializeProcThreadAttributeList(None, 1, None, &mut tam);
        let mut mem = vec![0usize; tam.div_ceil(size_of::<usize>())];
        let lista = LPPROC_THREAD_ATTRIBUTE_LIST(mem.as_mut_ptr() as *mut _);
        InitializeProcThreadAttributeList(Some(lista), 1, None, &mut tam)?;
        UpdateProcThreadAttribute(
            lista, 0, PROC_THREAD_ATTRIBUTE_DESKTOP_APP_POLICY as usize, Some(&politica as *const u32 as *const _),
            size_of::<u32>(), None, None,
        )?;
        let mut si = STARTUPINFOEXW { lpAttributeList: lista, ..Default::default() };
        si.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
        let mut pi = PROCESS_INFORMATION::default();
        let r = CreateProcessW(
            PCWSTR(largo(exe.as_os_str()).as_ptr()), Some(PWSTR(linha.as_mut_ptr())), None, None, false,
            EXTENDED_STARTUPINFO_PRESENT, None, None, &si.StartupInfo, &mut pi,
        );
        DeleteProcThreadAttributeList(lista);
        r?;
        let _ = CloseHandle(pi.hThread);
        let _ = CloseHandle(pi.hProcess);
    }
    Ok(())
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn guarda_copias_com_o_mesmo_nome_sem_perder_nenhuma() {
        let _ = unsafe { RoInitialize(RO_INIT_MULTITHREADED) };
        let base = std::env::temp_dir().join(format!("transcritor_teste_{}", std::process::id()));
        let mut itens = Vec::new();
        for (pasta, texto) in [("a", "um"), ("b", "dois")] {
            let p = base.join(pasta);
            std::fs::create_dir_all(&p).unwrap();
            let f = p.join("Áudio do João.ogg");
            std::fs::write(&f, texto).unwrap();
            let f = StorageFile::GetFileFromPathAsync(&HSTRING::from(f.as_os_str())).unwrap().join().unwrap();
            itens.push(f.cast::<IStorageItem>().unwrap());
        }
        let v = guardar(itens, &base.join("recebidos")).unwrap();
        let lidos: Vec<_> = v.iter().map(|p| std::fs::read_to_string(p).unwrap()).collect();
        assert_eq!(lidos, ["um", "dois"]);
        assert!(v.iter().all(|p| p.extension().is_some_and(|e| e == "ogg")));
        assert!(guardar([], &base.join("recebidos")).is_err());
        std::fs::remove_dir_all(&base).unwrap();
    }
}
