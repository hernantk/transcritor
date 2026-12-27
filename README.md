# Transcritor

Programa para Windows 10 (versão 1809 ou mais nova) e 11, de 64 bits, que transforma áudios em texto em português. Feito para os áudios do WhatsApp. Tudo acontece no computador: a internet só é usada uma vez, para baixar os modelos.

**[Baixar o instalador](https://github.com/hernantk/transcritor/releases/latest)** · [Pagar um café](https://buymeacoffee.com/hernantk)

- Áudio em português: transcreve.
- Áudio em outro idioma: transcreve e traduz para o português.

## Instalar

1. Baixe o instalador na [página de versões](https://github.com/hernantk/transcritor/releases/latest) e abra. No Windows 11, a opção "Aparecer no Compartilhar do Windows" pede a confirmação de administrador uma vez. Sem ela, o instalador não pede nada.
2. O instalador não tem assinatura digital, então o Windows pode mostrar "O Windows protegeu o computador". Clique em "Mais informações" e em "Executar assim mesmo".
3. Na primeira abertura, clique em "Baixar agora": 335 MB para a voz e mais 1,2 GB se quiser tradução. O download pode ser pausado e continua de onde parou.

## Usar

- **Compartilhar (Windows 11):** no WhatsApp ou no Explorador de Arquivos, escolha "Compartilhar" no áudio e depois "Transcritor". Se falhar, o motivo fica em `%LOCALAPPDATA%\Transcritor\compartilhar-erro.txt`.
- **Sozinho:** baixe o áudio no WhatsApp deste computador. O Transcritor percebe o arquivo novo, transcreve em segundo plano e avisa por notificação; clique nela para ver o texto. Ele olha a pasta do WhatsApp para Windows e a de Downloads (nesta, só arquivos com nome dado pelo WhatsApp). Para desligar: Ajustes, "Transcrever áudios baixados do WhatsApp".
- **Ditar:** em Ajustes, "Ditar segurando uma tecla", escolha a tecla. Depois, em qualquer programa, segure a tecla, espere aparecer "Ouvindo…", fale em português e solte: o texto entra onde você estiver digitando. Vem desligado. O microfone só é aberto enquanto a tecla está pressionada, o som não é gravado em disco e o texto fica no histórico como "Ditado". Não funciona em programas abertos como administrador.
- Arraste os áudios para a janela, copie o arquivo e pressione Ctrl+V, use "Escolher áudios" ou clique com o botão direito no arquivo e escolha "Abrir com" > "Transcritor".
- `Ctrl + Shift + F9` mostra ou esconde a janela a partir de qualquer programa. Dá para trocar em Ajustes.
- O programa inicia com o Windows e fica em segundo plano, ao lado do relógio. Para mudar, desmarque a opção no instalador ou desligue "Iniciar com o Windows" nos ajustes.
- Fechar a janela não encerra o programa. Para sair de vez, clique com o botão direito no ícone e escolha "Sair".
- Se o idioma for detectado errado, escolha o idioma certo na parte de baixo e clique em "Refazer".
- Em Ajustes ficam o modo Rápido ou Preciso, a cópia automática, o tema e a opção de não manter o modelo na memória.

Formatos: OGG/Opus, MP3, M4A, AAC, WAV e também FLAC e AMR.

## Compilar

Requisitos:

| Programa | Observação |
|---|---|
| Visual Studio Build Tools 2022 | com "Desenvolvimento para desktop com C++" |
| Rust (rustup) | a versão certa é instalada sozinha, por `app\rust-toolchain.toml` |
| Vulkan SDK 1.4 | define a variável `VULKAN_SDK` |
| Inno Setup 6.7 | `winget install JRSoftware.InnoSetup` |

Na pasta `transcritor`:

```powershell
powershell -ExecutionPolicy Bypass -File .\compilar.ps1
```

O script baixa o código dos motores em versões fixas, confere o SHA-256, compila, roda os testes e gera `dist\Transcritor` e o instalador. Usa `C:\tc` como pasta de trabalho, porque caminhos longos quebram a compilação; mude com `-Trabalho`. Com `-SoAplicativo`, recompila só o aplicativo.

## Pastas

| Pasta | Conteúdo |
|---|---|
| `transcritor\app` | aplicativo em Rust e interface em Slint (`ui`) |
| `transcritor\compartilhar` | recebe os áudios do "Compartilhar" do Windows e os entrega ao aplicativo |
| `transcritor\motores` | os dois motores em C++ e o protocolo comum |
| `transcritor\instalador` | script do Inno Setup |
| `transcritor\ferramentas` | gera a lista de licenças das bibliotecas |
| `transcritor\licencas` | licenças que acompanham o programa |

As escolhas técnicas e as medições estão em [ARQUITETURA.md](ARQUITETURA.md).

## Autor e apoio

- https://buymeacoffee.com/hernantk

## Licença

Licenciado sob Apache 2.0. Consulte [LICENSE](LICENSE). Os componentes e modelos de terceiros têm licenças próprias, listadas em [transcritor/licencas](transcritor/licencas/LEIA-ME.txt).
