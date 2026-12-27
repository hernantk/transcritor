# Arquitetura

O programa é dividido em três processos. A janela nunca espera pelo modelo.

```
Transcritor.exe (Rust + Slint)
  janela, bandeja, atalho global, fila, histórico, ajustes
  decodificação de áudio para 16 kHz mono
        |
        | stdin/stdout (sem rede)
        |
        +-- motores\voz\motor-voz.exe              transcribe.cpp   áudio -> texto + idioma
        +-- motores\traducao\motor-traducao.exe    llama.cpp        texto -> português
```

Motivos da separação:

- **Abertura rápida:** a janela não carrega nenhuma biblioteca de IA.
- **Estabilidade:** se o driver de vídeo falhar, só o motor cai. O programa o reabre e, até ser fechado, usa a CPU.
- **Memória:** encerrar o motor devolve toda a RAM e a memória de vídeo.
- **Compatibilidade:** os dois motores usam versões diferentes da biblioteca ggml, que não conviveriam no mesmo processo.

O motor de voz fica aberto em segundo plano. Com a opção "Manter pronto" desligada, ele fecha após 20 segundos parado. O de tradução só abre quando aparece um áudio em outro idioma e fecha após 5 minutos sem uso.

## Caminho de um áudio

1. O arquivo chega por arrastar, Ctrl+V, "Compartilhar" do Windows, "Abrir com" ou "Escolher áudios" e entra na fila. Vários arquivos juntos entram na ordem natural do nome, que no WhatsApp é a ordem de envio.
2. O áudio é decodificado e convertido para 16 kHz mono.
3. Um detector de fala separa os trechos falados. Silêncio e chiado não chegam ao modelo.
4. Um detector de idioma ouve o começo. O idioma só é imposto ao modelo quando há segurança; caso contrário, a decisão é feita pelo texto. Na dúvida, vale português.
5. O texto aparece trecho a trecho.
6. Se o idioma não for português, o texto é traduzido direto para português do Brasil, sem passar pelo inglês. O original continua disponível.
7. O resultado vai para o histórico e, se a opção estiver ligada, para a área de transferência.

## Modelos

| Uso | Modelo | Tamanho | Licença |
|---|---|---|---|
| Modo Rápido | Cohere Transcribe 2.0 nano, Q4_K_M | 335 MB | Apache 2.0 |
| Modo Preciso | Cohere Transcribe 2.0 nano, Q8_0 | 528 MB | Apache 2.0 |
| Idiomas que o Cohere não cobre | Whisper small, Q4_K_M | 172 MB | MIT |
| Tradução | Hy-MT3 1.8B, IQ4_XS | 1,03 GB | Apache 2.0 |
| Detecção de fala (no instalador) | Silero VAD 6.2 | 1,2 MB | MIT |
| Detecção de idioma (no instalador) | ECAPA VoxLingua107, Q8_0 | 27 MB | Apache 2.0 |

Os endereços apontam para uma revisão fixa e cada arquivo é conferido por SHA-256 (`app/src/lista_modelos.rs`).

### Por que não whisper.cpp

A alternativa foi escolhida por medição, no mesmo computador e com os mesmos áudios. Erro em % de palavras (menor é melhor):

| Modelo | Fala lida | Formato WhatsApp, fala espontânea | Com ruído forte (5 dB) | Fala 1,4x mais rápida |
|---|---|---|---|---|
| **Cohere nano Q4 (Rápido)** | 4,9 | 13,8 | 32,0 | 15,1 |
| **Cohere nano Q8 (Preciso)** | 4,9 | 13,2 | 30,6 | 14,7 |
| Whisper large-v3-turbo Q4 | 4,0 | 14,9 | 37,7 | 18,2 |
| Whisper small Q5 | 7,8 | 24,4 | 60,0 | 28,3 |

Com o motor entregue e os trechos já no tamanho final, o erro nas três últimas colunas ficou em 13,4, 32,0 e 14,8 no Rápido e em 14,3, 30,4 e 14,5 no Preciso. Ou seja, o Preciso só ajuda um pouco com ruído; em áudio limpo os dois se equivalem.

Tempo para 1 minuto de áudio, só com o processador (8 núcleos): 2,1 s no Cohere nano Q4, 12,5 s no Whisper turbo Q4 e 29 s no Whisper turbo pelo whisper.cpp. O Whisper processa sempre janelas de 30 segundos, mesmo em áudios curtos.

O transcribe.cpp usa a mesma base do whisper.cpp (ggml) e roda os dois modelos.

### Tamanho dos trechos

Trechos de 14 s no modo Rápido e de 28 s no Preciso; o primeiro tem até 10 s, para o texto aparecer logo. No modo Rápido, trechos de 8 s aumentaram o erro com ruído de 32,3% para 38,6%.

### Tradução

Qualidade (chrF, 11 idiomas, 6 frases cada; maior é melhor) e velocidade na CPU:

| Arquivo | chrF | Caracteres por segundo | Tamanho |
|---|---|---|---|
| **IQ4_XS** | 56,0 | 65 | 1,03 GB |
| Q4_K_M oficial | 55,9 | 46 | 1,35 GB |

A amostra é pequena: serve para mostrar que o arquivo menor não perde qualidade, não para afirmar que é melhor.

### Treinar um modelo do zero

Descartado. Exigiria dezenas de milhares de horas de áudio transcrito e semanas de placa de vídeo para, no melhor caso, chegar perto de um modelo de 335 MB que já existe.

## Compartilhar do Windows

O Windows só lista no "Compartilhar" programas com um pacote registrado. O instalador registra um pacote que tem apenas o manifesto e dois ícones, e os programas continuam na pasta de instalação. O OneDrive usa o mesmo desenho.

- `Compartilhar.exe` é separado do programa principal. O Windows o abre com os áudios, ele copia os arquivos para `recebidos`, na pasta de dados, e chama o `Transcritor.exe`. O programa apaga essas cópias depois de um dia.
- O pacote não é assinado. O Windows 11 aceita isso se o registro for feito por um administrador, daí a confirmação única. Um certificado próprio, só na conta do usuário, foi testado e recusado (`0x800B0109`): teria de valer para o computador inteiro, também com administrador.
- A confirmação não se repete nas atualizações, a não ser que o pacote ou a pasta de instalação mudem. A instalação silenciosa não registra o pacote.
- No Windows 10 a opção não aparece, porque ele não aceita pacote sem assinatura.

## Áudios baixados do WhatsApp

O WhatsApp para Windows só grava um áudio como arquivo quando o usuário mexe nele (baixar, compartilhar, abrir). Os arquivos ficam em `%LOCALAPPDATA%\Packages\5319275A.WhatsAppDesktop_cv1g1gvanyjgm\LocalState\sessions\<id>\transfers\<ano-semana>`. O `vigia.rs` recebe do Windows os nomes dos arquivos criados ali e em Downloads.

- Só arquivos novos entram, e só depois de completos. O programa não lê conversas nem os bancos de dados do WhatsApp.
- Compartilhar um áudio também o grava nessa pasta. Cada áudio é reconhecido pelo tamanho e pelas pontas do conteúdo, e o que chegou há menos de 2 minutos não é repetido.
- A janela não abre. A notificação "Transcrevendo" só aparece se demorar mais de 1,2 s, e a do texto pronto a substitui.
- Essa pasta interna não é documentada: uma atualização do WhatsApp pode mudá-la. Nesse caso, salvar o áudio em Downloads continua funcionando.
- Áudio baixado com o Transcritor fechado não é recuperado depois.

Medido neste PC (RX 6700 XT), da gravação do arquivo até a notificação na tela: 1 s para um áudio de 6 s. Em um de 6 min, "Transcrevendo" apareceu em 1,9 s e o texto em 4,8 s. Os testes usaram pastas próprias (variável `TRANSCRITOR_VIGIAR`) e a pasta Downloads real; o botão de baixar do WhatsApp não foi testado.

## Ditado

Segurar a tecla grava, soltar transcreve e cola. A ideia veio do [Hex](https://anoma.ly/hex/); o código é próprio.

- **Tecla:** `RegisterHotKey` avisa quando ela é pressionada e `GetAsyncKeyState` consulta só ela até ser solta. Um gancho de teclado (`WH_KEYBOARD_LL`) daria mais opções de tecla, mas faria o programa ver tudo o que é digitado e costuma alarmar antivírus.
- **Microfone (`microfone.rs`):** WASAPI, já convertido pelo Windows para 16 kHz mono. O som fica só na memória. Continua por 150 ms depois de soltar e para sozinho em 5 minutos.
- **Fila:** o ditado entra na frente dos arquivos que esperam, mas não interrompe o que está em andamento. O idioma é sempre português. Pausas não viram parágrafos, porque uma quebra de linha poderia enviar uma mensagem ou executar um comando.
- **Colar (`ditado.rs`):** guarda a área de transferência, copia o texto, envia Ctrl+V e, depois de 500 ms, devolve o que havia. O texto ditado não entra no histórico do Windows (Win+V). Formatos que não ficam em memória comum, como metarquivos, não são devolvidos.
- **Janela errada:** se o usuário trocou de janela antes de o texto ficar pronto, nada é colado; o texto fica copiado e um aviso explica.
- **Aviso na tela (`balao.rs`):** janela própria do Windows que não recebe foco nem cliques. Com o Slint, mostrar a janela tiraria o foco do programa em que o texto vai entrar.
- **Programas abertos como administrador:** o Windows esconde deste programa o estado da tecla e recusa a colagem. O aviso aparece ao pressionar.

Medido neste PC (RX 6700 XT, modo Rápido, motor já aberto): o microfone abre em cerca de 75 ms, e uma fala de 6,3 s levou de 87 a 126 ms para virar texto na janela (6 repetições, contadas a partir do som já entregue à fila; os 150 ms depois de soltar a tecla não entram na conta).

## GPU e CPU

- **Vulkan** na GPU: o mesmo instalador serve para AMD, NVIDIA e Intel. CUDA só atenderia NVIDIA e aumentaria muito o pacote.
- O Vulkan é carregado em tempo de execução. Sem driver compatível, o programa usa a CPU.
- Só placas dedicadas são usadas. Vídeo integrado divide a memória com o processador e não foi testado.
- O código de CPU é compilado em variantes e escolhe a melhor para cada processador.

## Bibliotecas

| Função | Escolha |
|---|---|
| Linguagem | Rust (MSVC); motores em C++ |
| Interface | Slint 1.19, desenhada por software. A licença gratuita exige o crédito que está em Ajustes, "Sobre" |
| OGG/Opus | libopus, embutida, com leitor de Ogg próprio |
| MP3, M4A, AAC, WAV | Symphonia; o que ela não abre vai para o Media Foundation do Windows |
| Histórico e busca | SQLite com FTS5 |
| Download | ureq, com o TLS do Windows |
| Atalho, colar, microfone, instância única | API do Windows |
| Instalador | Inno Setup, por usuário, sem pedir administrador |

## Tempos medidos no programa pronto

Ryzen 7 5700X3D (8 núcleos), 32 GB, Radeon RX 6700 XT, Windows 11. O tempo vai do envio do arquivo ao texto final, com o motor já aberto. Outros programas ocupavam de 45% a 79% do processador durante a medição.

| Áudio | Placa, Rápido | Placa, Preciso | Processador, Rápido | Processador, Preciso |
|---|---|---|---|---|
| 10 s | 0,5 s | 0,4 s | 0,7 s | 0,9 s |
| 1 min | 1,2 s | 1,0 s | 2,8 a 3,6 s | 3,4 s |
| 5 min | 4,7 s | 3,3 s | 12,2 s | 15,7 s |
| 11 s em inglês, abrindo o tradutor | 4,7 s | 2,9 s | 2,5 s | 2,4 s |
| 13 s em espanhol, tradutor já aberto | 1,0 s | 1,0 s | 2,8 s | 3,2 s |

- Na placa, os dois modos têm velocidade parecida; a diferença entre as colunas vem da variação de carga da máquina.
- Com o processador quase todo tomado por outro programa, 1 minuto de áudio levou até 17,5 s no processador e 5,8 s na placa.
- No primeiro áudio depois de instalar, o driver de vídeo prepara os programas da placa. Só ele demora mais: 7 a 9 s.
- Abertura da janela no programa instalado: de 81 a 96 ms; com o processador muito ocupado, de 262 a 883 ms. A abertura logo depois de ligar o computador não foi medida.
- Memória: janela 25 MB; motor de voz cerca de 120 MB com placa, 350 MB (Rápido) ou 530 MB (Preciso) no processador; tradutor cerca de 1,2 GB enquanto aberto.

## O que foi testado e o que não foi

Testado: OGG/Opus, MP3, M4A, AAC, WAV, FLAC e AMR; arquivo vazio, cortado, sem fala e que não é áudio; ordem da fila; cancelar; refazer com outro idioma; colar; cópia automática; busca e limpeza do histórico; download com pausa, retomada e falta de internet; computador sem Vulkan; pasta com acento; queda do motor no meio de um áudio; instalar, atualizar e desinstalar.

Limites:

- Os áudios de teste são gravações públicas de pessoas reais (CORAA-MUPE, entrevistas espontâneas em português, e FLEURS), convertidas para o formato do WhatsApp. O ruído e a fala rápida foram aplicados sobre elas. De áudio real do WhatsApp, só um foi testado (25/12/2026, 15 s).
- As regras de detecção de idioma foram ajustadas nos mesmos áudios em que foram medidas. Áudios de menos de 4 segundos em outro idioma erram mais.
- O "Compartilhar" funcionou por inteiro em um computador com Windows 11 em 25/12/2026: registro como administrador pelo instalador e uma mensagem de voz do WhatsApp entregue ao programa. Falta testar a remoção do pacote registrado ao desinstalar.
- A primeira transcrição depois de instalar levou 18,5 s para 15 s de áudio, com o download dos outros modelos em andamento. As seguintes levaram 0,2 s para 7 s de áudio. A causa da demora inicial não foi investigada.
- Arrastar com o mouse, o menu "Abrir com" do Explorador, o ícone ao lado do relógio e o pressionar do atalho não foram exercitados à mão: os testes acionaram o código que cada um chama.
- No ditado, a fala do teste foi gerada por voz sintética e entregue direto à fila; a tecla foi simulada e o microfone real gravou só o ambiente. Falta testar com uma pessoa falando, em programas como WhatsApp, Word e navegador, com microfone Bluetooth, com o microfone bloqueado pelo Windows e em programa aberto como administrador.
- Só houve teste em uma máquina, com placa AMD e Windows 11. Falta testar NVIDIA, Intel e Windows 10.
- Não foram testados arquivos HE-AAC nem a pergunta do desinstalador sobre apagar os dados.
- Com ruído muito alto, cerca de uma em cada três palavras sai errada.

## Onde ficam os dados

`%LOCALAPPDATA%\Transcritor`: `historico.db`, `preferencias.json`, `modelos\` e `recebidos\` (áudios que chegaram pelo "Compartilhar", apagados depois de um dia). O histórico não é criptografado. Textos apagados são sobrescritos no arquivo.
