<p align="center"><img src="data/io.github.vitoramaral10.DualSenseOficina.svg" width="112" alt=""></p>

# DualSense Oficina

[![ci](https://github.com/vitoramaral10/dualsense-oficina/actions/workflows/ci.yml/badge.svg)](https://github.com/vitoramaral10/dualsense-oficina/actions/workflows/ci.yml)

Aplicativo nativo do Linux (GTK4 + libadwaita) para testar controles, calibrar o DualSense e configurar o 8BitDo Ultimate 2.

*Native Linux app (GTK4, Rust) to test game controllers, calibrate DualSense sticks and configure the 8BitDo Ultimate 2 Wireless. Interface in Brazilian Portuguese.*

![Aba Configurar do 8BitDo Ultimate 2, com dados simulados](docs/configurar.png)

> **Use por sua conta e risco.** Calibrar e configurar gravam na memória do controle. Projeto independente, sem ligação com Sony, Microsoft ou 8BitDo.

| Controle | Ligação | O que dá para fazer |
|---|---|---|
| DualSense (`054c:0ce6`) | cabo USB, com o Bluetooth desconectado | testar e calibrar |
| 8BitDo Ultimate 2 no modo X-input (`2dc8:310b`) | cabo ou receptor | testar analógicos, gatilhos, botões e vibração; recalibrar; configurar |
| 8BitDo Ultimate 2 no modo D-input (`2dc8:6012`) | cabo ou receptor | o mesmo, mais L4, R4, PL, PR, bateria e movimento |
| Xbox 360, One, Series e Elite, da Microsoft (`045e`) | cabo, receptor do 360 ou Bluetooth | testar analógicos, gatilhos, botões, Share, pás do Elite e vibração; ver o firmware |

Com mais de um ligado, um seletor na barra de título escolhe qual usar. No DualSense:

- **Testes:** centro e alcance dos analógicos, 19 botões, gatilhos, touchpad e sensor de movimento.
- **Vibração e som:** motores, resistência do L2/R2, luz, alto-falante, fone e microfone.
- **Calibrar:** centro e alcance dos analógicos, com backup, desfazer e gravação confirmada.

No 8BitDo Ultimate 2:

- **Calibrar:** guia o procedimento oficial, feito pelos botões do controle, e compara a medida de antes com a de depois. O computador não envia nada.
- **Configurar** (só no X-input): três perfis com função de cada botão (L4, R4, PL e PR aceitam combinação), curso dos analógicos e gatilhos, vibração, giroscópio, luzes e macros gravadas do próprio controle.

No Xbox não há aba de calibração: não há comando público para isso. O programa usa o driver do kernel, que não expõe os motores dos gatilhos. O Xbox original e o firmware antigo do One por Bluetooth, que mandam os botões em outra ordem, não são reconhecidos.

## O que já foi testado em controle real

| | Confirmado | Ainda não |
|---|---|---|
| DualSense | testes, som, luz, leitura do firmware | ciclo completo de calibrar, desfazer e gravar |
| 8BitDo Ultimate 2 (firmware 1.10) | os 21 botões no D-input, leitura e gravação da configuração no X-input | macros e recalibração |
| Xbox | nada: os códigos foram conferidos no driver do Linux e na base do SDL | tudo |

Relatos são bem-vindos nas issues, principalmente de Xbox.

## Instalar

### Binário pronto

Para Linux x86_64 com glibc 2.39+, GTK 4.12+ e libadwaita 1.6+, como o Debian 13 ou o Arch. O som também precisa de PipeWire e `pactl`.

| Distro | Dependências |
|---|---|
| Debian 13 | `sudo apt install make libgtk-4-1 libadwaita-1-0 librsvg2-common pulseaudio-utils` |
| Arch | `sudo pacman -S --needed make gtk4 libadwaita libpulse` |

Baixe o `.tar.gz` da [última release](https://github.com/vitoramaral10/dualsense-oficina/releases/latest) e rode na pasta do download:

```bash
tar -xzf dualsense-oficina-*-x86_64-linux.tar.gz && cd dualsense-oficina-*-x86_64-linux && make install
```

### Compilar

Precisa também de Rust 1.92+. No Arch:

```bash
sudo pacman -S --needed base-devel git rust gtk4 libadwaita libpulse
```

Depois:

```bash
git clone https://github.com/vitoramaral10/dualsense-oficina.git && cd dualsense-oficina && make && make install
```

Para só rodar, sem instalar: `cargo run --release`.

### Depois de instalar

Os dois jeitos instalam em `~/.local`, com ícone e entrada no menu; `make uninstall`, na mesma pasta, desfaz.

Se faltar permissão, o aplicativo mostra o comando da regra em `udev/70-dualsense.rules`. Para instalar à mão, rode na pasta do projeto ou do pacote baixado e reconecte o controle:

```bash
sudo cp udev/70-dualsense.rules /etc/udev/rules.d/ && sudo udevadm control --reload-rules
```

Para o 8BitDo entrar em D-input, ligue-o segurando B, com o receptor no PC; ligado só com o Home, ele volta ao X-input. Não há troca por comando: o `81 05 00 51 00`, descrito por terceiros como troca de modo, na prática põe o controle e o receptor no modo de gravação de firmware (`2dc8:3208`).

## Como a calibração protege o controle

1. Lê os 12 valores atuais e salva em `~/.local/share/dualsense-oficina`. Sem backup, nada muda.
2. Calibra só a memória volátil: desligar o controle descarta a mudança.
3. Cancelar, falhar ou fechar a janela no meio restaura os valores e confere a leitura.
4. Só o botão Gravar, com confirmação, escreve na memória permanente.

O DualSense Edge e controles que não informam a calibração atual (comum em cópias) não são calibrados.

## Como a configuração do 8BitDo é gravada

1. Você edita uma cópia; nada vai ao controle até clicar em Gravar no controle. A exceção é o tema das luzes, que muda na hora.
2. Antes de gravar, o programa relê o controle, para se ele mudou desde a leitura e salva um backup em `~/.local/share/dualsense-oficina`.
3. Só o trecho alterado é escrito, e depois relido para conferir.
4. Só o `2dc8:310b` recebe comandos, e só os conferidos num controle real, com firmware 1.10, pelo projeto de origem.

## Créditos

O formato e o protocolo de configuração do 8BitDo vêm do [8bitdo-ultimate2-linux](https://github.com/MiguelSanzBr/8bitdo-ultimate2-linux) (MIT), de Miguel Sanz; a licença está em [LICENCAS.md](LICENCAS.md). O procedimento de recalibração é o da [8BitDo](https://support.8bitdo.com/faq/ultimate-2-wireless-controller.html).

Os comandos de calibração vêm do [DualShock Calibration GUI](https://github.com/dualshock-tools/dualshock-tools.github.io) (MIT), de the_al e colaboradores.

## Licença

[MIT](LICENSE). Avisos de terceiros em [LICENCAS.md](LICENCAS.md).
