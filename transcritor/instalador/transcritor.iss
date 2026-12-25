; Instalador do Transcritor (Inno Setup 6.7). Chamado por compilar.ps1, que define Versao, Origem e Saida.
#ifndef Versao
  #define Versao "1.2.0"
#endif
#ifndef Origem
  #define Origem "..\dist\Transcritor"
#endif
#ifndef Saida
  #define Saida "..\dist"
#endif

[Setup]
AppId={{6E0B7E0B-6C52-4E0B-9E0C-6F1D7A0C5B21}
AppName=Transcritor
AppVersion={#Versao}
AppVerName=Transcritor {#Versao}
VersionInfoVersion={#Versao}
DefaultDirName={autopf}\Transcritor
DisableProgramGroupPage=yes
DisableDirPage=auto
; Instala so para o usuario atual: nao pede senha de administrador.
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.17763
OutputDir={#Saida}
OutputBaseFilename=Transcritor-{#Versao}-instalador
SetupIconFile=..\app\recursos\icone.ico
UninstallDisplayIcon={app}\Transcritor.exe
UninstallDisplayName=Transcritor
Compression=lzma2/ultra64
SolidCompression=yes
LZMAUseSeparateProcess=yes
WizardStyle=modern dynamic
ChangesAssociations=yes
CloseApplications=no

[Languages]
Name: "ptbr"; MessagesFile: "compiler:Languages\BrazilianPortuguese.isl"

[Tasks]
Name: "desktop"; Description: "Criar atalho na área de trabalho"
; Ate a 1.1.0 esta tarefa se chamava "inicio" e vinha desmarcada. O nome novo faz o Inno ignorar aquela escolha guardada.
Name: "iniciar"; Description: "Iniciar com o Windows e ficar em segundo plano, ao lado do relógio"
; O Windows so poe na lista programas com pacote registrado, e registrar pede administrador uma vez; ver compartilhar\src\main.rs.
Name: "compartilhar"; Description: "Aparecer no Compartilhar do Windows (pede a confirmação de administrador uma vez)"; Check: AceitaCompartilhar

[InstallDelete]
; Atualizacao: tira os motores antigos para nao misturar versoes.
Type: filesandordirs; Name: "{app}\motores"

[Files]
Source: "{#Origem}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{autoprograms}\Transcritor"; Filename: "{app}\Transcritor.exe"
Name: "{autodesktop}\Transcritor"; Filename: "{app}\Transcritor.exe"; Tasks: desktop

[Registry]
; "Abrir com": registra o programa e o oferece para cada extensao, sem trocar o programa padrao de ninguem.
Root: HKA; Subkey: "Software\Classes\Applications\Transcritor.exe"; ValueType: string; ValueName: "FriendlyAppName"; ValueData: "Transcritor"; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Classes\Applications\Transcritor.exe\shell\open"; ValueType: string; ValueName: "MultiSelectModel"; ValueData: "Player"
Root: HKA; Subkey: "Software\Classes\Applications\Transcritor.exe\shell\open\command"; ValueType: string; ValueData: """{app}\Transcritor.exe"" ""%1"""
Root: HKA; Subkey: "Software\Classes\Transcritor.Audio"; ValueType: string; ValueData: "Áudio"; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Classes\Transcritor.Audio\Application"; ValueType: string; ValueName: "ApplicationName"; ValueData: "Transcritor"
Root: HKA; Subkey: "Software\Classes\Transcritor.Audio\DefaultIcon"; ValueType: string; ValueData: "{app}\Transcritor.exe,0"
Root: HKA; Subkey: "Software\Classes\Transcritor.Audio\shell\open"; ValueType: string; ValueName: "MultiSelectModel"; ValueData: "Player"
Root: HKA; Subkey: "Software\Classes\Transcritor.Audio\shell\open\command"; ValueType: string; ValueData: """{app}\Transcritor.exe"" ""%1"""
#define Ext(str e) \
  'Root: HKA; Subkey: "Software\Classes\Applications\Transcritor.exe\SupportedTypes"; ValueType: string; ValueName: ".' + e + '"; ValueData: ""' + NewLine + \
  'Root: HKA; Subkey: "Software\Classes\.' + e + '\OpenWithProgids"; ValueType: string; ValueName: "Transcritor.Audio"; ValueData: ""; Flags: uninsdeletevalue uninsdeletekeyifempty'
#emit Ext("ogg")
#emit Ext("opus")
#emit Ext("oga")
#emit Ext("mp3")
#emit Ext("m4a")
#emit Ext("aac")
#emit Ext("wav")
#emit Ext("mpeg")
#emit Ext("mpga")
#emit Ext("flac")
#emit Ext("amr")
#emit Ext("wma")
; Identidade das notificacoes: o programa cria a chave no primeiro aviso.
Root: HKCU; Subkey: "Software\Classes\AppUserModelId\Transcritor.App"; ValueType: none; Flags: uninsdeletekey dontcreatekey
; Inicio automatico: a mesma entrada que a tela de ajustes liga e desliga.
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "Transcritor"; ValueData: """{app}\Transcritor.exe"" --bandeja"; Tasks: iniciar; Flags: uninsdeletevalue
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: none; ValueName: "Transcritor"; Flags: uninsdeletevalue dontcreatekey

[Run]
Filename: "{app}\Transcritor.exe"; Description: "Abrir o Transcritor"; Flags: nowait postinstall skipifsilent

[UninstallRun]
Filename: "{app}\Transcritor.exe"; Parameters: "--encerrar"; Flags: runhidden; RunOnceId: "Encerrar"

[Code]
function AceitaCompartilhar: Boolean;
var
  V: TWindowsVersion;
begin
  GetWindowsVersionEx(V);
  Result := (V.Major >= 10) and (V.Build >= 22000);
end;

const
  ChaveInicio = 'Software\Microsoft\Windows\CurrentVersion\Run';
  ChaveInstalado = 'Software\Microsoft\Windows\CurrentVersion\Uninstall\{6E0B7E0B-6C52-4E0B-9E0C-6F1D7A0C5B21}_is1';

var
  InicioConferido: Boolean;

{ Em uma atualizacao vale o que esta ligado agora: a tela de ajustes do programa pode ter mudado a escolha.
  /TASKS na linha de comando continua mandando. }
procedure CurPageChanged(Pagina: Integer);
var
  Sim, Nao: String;
begin
  if (Pagina <> wpSelectTasks) or InicioConferido or (ExpandConstant('{param:TASKS|-}') <> '-') then
    exit;
  InicioConferido := True;
  RegQueryStringValue(HKCU, ChaveInstalado, 'Inno Setup: Selected Tasks', Sim);
  RegQueryStringValue(HKCU, ChaveInstalado, 'Inno Setup: Deselected Tasks', Nao);
  if Pos('iniciar', Sim + ',' + Nao) = 0 then
    exit;
  if RegValueExists(HKCU, ChaveInicio, 'Transcritor') then
    WizardSelectTasks('iniciar')
  else
    WizardSelectTasks('!iniciar');
end;

procedure CurStepChanged(Passo: TSetupStep);
var
  Codigo: Integer;
  Exe: String;
begin
  if (Passo = ssPostInstall) and not WizardIsTaskSelected('iniciar') then
    RegDeleteValue(HKCU, ChaveInicio, 'Transcritor');
  { Instalacao silenciosa nao pode abrir o pedido de administrador. }
  if (Passo <> ssPostInstall) or not AceitaCompartilhar or WizardSilent then
    exit;
  Exe := ExpandConstant('{app}\compartilhar\Compartilhar.exe');
  if not WizardIsTaskSelected('compartilhar') then
    Exec(Exe, '--remover', '', SW_HIDE, ewWaitUntilTerminated, Codigo)
  else if Exec(Exe, '--registrado', '', SW_HIDE, ewWaitUntilTerminated, Codigo) and (Codigo = 0) then
    Log('Compartilhar ja estava registrado')
  else if not ShellExec('runas', Exe, '--registrar', '', SW_HIDE, ewWaitUntilTerminated, Codigo) or (Codigo <> 0) then
  begin
    Log('Compartilhar nao foi registrado: ' + IntToStr(Codigo));
    SuppressibleMsgBox('O Transcritor foi instalado, mas não conseguiu entrar no Compartilhar do Windows.' + #13#10#13#10 +
      'O resto funciona normalmente: arraste o áudio, use Ctrl + V ou "Abrir com".' + #13#10#13#10 +
      'Detalhes em ' + ExpandConstant('{localappdata}\Transcritor\compartilhar-erro.txt'), mbInformation, MB_OK, IDOK);
  end;
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  Codigo: Integer;
  Exe: String;
begin
  Result := '';
  Exe := ExpandConstant('{app}\Transcritor.exe');
  if FileExists(Exe) then
    Exec(Exe, '--encerrar', '', SW_HIDE, ewWaitUntilTerminated, Codigo);
end;

procedure CurUninstallStepChanged(Passo: TUninstallStep);
var
  Dados, Exe: String;
  Codigo: Integer;
begin
  if Passo = usUninstall then
  begin
    Exe := ExpandConstant('{app}\compartilhar\Compartilhar.exe');
    if FileExists(Exe) and Exec(Exe, '--remover', '', SW_HIDE, ewWaitUntilTerminated, Codigo) and (Codigo <> 0) and
       not UninstallSilent then
      ShellExec('runas', Exe, '--remover', '', SW_HIDE, ewWaitUntilTerminated, Codigo);
  end;
  if Passo <> usPostUninstall then
    exit;
  Dados := ExpandConstant('{localappdata}\Transcritor');
  { Em modo silencioso nao pergunta e mantem os dados. }
  if DirExists(Dados) and not UninstallSilent then
    if MsgBox('Apagar também o histórico e os arquivos de reconhecimento baixados?' + #13#10#13#10 +
              'Escolha Não se pretende instalar de novo.', mbConfirmation, MB_YESNO or MB_DEFBUTTON2) = IDYES then
      DelTree(Dados, True, True, True);
end;
