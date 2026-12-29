//! 8BitDo Ultimate 2 nos dois modos e controles Xbox. No X-input, o evdev do kernel já deixa o usuário abrir o controle, mas
//! não traz os quatro botões extras do 8BitDo. No D-input, o hidraw traz tudo e precisa da regra do udev.
use super::Modelo;
use super::hid;
use super::relatorio::{Entrada, direcional};
use anyhow::{Context, Result, bail};
use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Read, Write};
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Nome de cada botão, na mesma ordem dos equivalentes do DualSense. Os quatro últimos só chegam no D-input.
pub const BOTOES: [&str; 21] = [
    "X",
    "A",
    "B",
    "Y",
    "LB",
    "RB",
    "LT",
    "RT",
    "Menos (−)",
    "Mais (+)",
    "L3",
    "R3",
    "Home",
    "Cima",
    "Direita",
    "Baixo",
    "Esquerda",
    "L4",
    "R4",
    "PL",
    "PR",
];

/// Os 17 primeiros são os de [`BOTOES`], com os nomes do Xbox.
const BOTOES_DO_XBOX: [&str; 17] =
    ["X", "A", "B", "Y", "LB", "RB", "LT", "RT", "View", "Menu", "L3", "R3", "Xbox", "Cima", "Direita", "Baixo", "Esquerda"];
const BOTOES_COM_SHARE: [&str; 18] = com_extras(["Share"]);
const BOTOES_COM_PAS: [&str; 21] = com_extras(["Pá direita de cima", "Pá direita de baixo", "Pá esquerda de cima", "Pá esquerda de baixo"]);

const fn com_extras<const E: usize, const N: usize>(extras: [&'static str; E]) -> [&'static str; N] {
    let mut todos = [""; N];
    let mut i = 0;
    while i < N {
        todos[i] = if i < 17 { BOTOES_DO_XBOX[i] } else { extras[i - 17] };
        i += 1;
    }
    todos
}

/// Código do kernel e posição em [`BOTOES`]; gatilhos e direcional chegam como eixos.
const TECLAS: [(usize, u32); 11] =
    [(0x133, 0), (0x130, 1), (0x131, 2), (0x134, 3), (0x136, 4), (0x137, 5), (0x13a, 8), (0x13b, 9), (0x13d, 10), (0x13e, 11), (0x13c, 12)];
/// Botão Share do Xbox Series.
const SHARE: [(usize, u32); 1] = [(0xa7, 17)];
/// Pás do Elite: os códigos novos do kernel e os que ele usava antes, que o xpadneo mantém.
const PAS: [(usize, u32); 8] = [(0x225, 17), (0x227, 18), (0x224, 19), (0x226, 20), (0x2c4, 17), (0x2c5, 18), (0x2c6, 19), (0x2c7, 20)];
/// O Elite 2 com firmware antigo por Bluetooth repete os botões comuns a partir daqui, e LB e RB cairiam nos códigos das pás.
const COPIA_DE_B: usize = 0x2c0;
/// View e Xbox no firmware antigo por Bluetooth, que os manda como teclas de navegador.
const TECLAS_ANTIGAS: [(usize, u32); 2] = [(0x9e, 8), (0xac, 12)];
/// X, Y, gatilho esquerdo, X e Y da direita, gatilho direito e direcional.
const EIXOS: [u8; 8] = [0, 1, 2, 3, 4, 5, 16, 17];
/// A mesma ordem no Xbox por Bluetooth: a direita vem em Z e RZ; os gatilhos, em freio e acelerador.
const EIXOS_BLUETOOTH: [u8; 8] = [0, 1, 10, 2, 5, 9, 16, 17];
/// Xbox 360 e os seus receptores: a versão USB deles não é a do firmware do controle.
const XBOX_360: [&str; 6] = ["028e", "028f", "0291", "02a1", "02a9", "0719"];
/// Curso a partir do qual o gatilho conta como botão apertado.
const GATILHO_APERTADO: u8 = 30;

const LER: libc::c_ulong = 2;
const ESCREVER: libc::c_ulong = 1;

const fn pedido(direcao: libc::c_ulong, numero: u8, tamanho: usize) -> libc::c_ulong {
    direcao << 30 | (tamanho as libc::c_ulong) << 16 | (b'E' as libc::c_ulong) << 8 | numero as libc::c_ulong
}

struct Xinput {
    evento: Evento,
    arquivo: File,
    /// Efeito de vibração já registrado no kernel; -1 pede um novo.
    efeito: i16,
}

/// Um controle visto pelo kernel e como ler o que ele manda.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Evento {
    caminho: PathBuf,
    modelo: Modelo,
    eixos: [u8; EIXOS.len()],
    extras: &'static [(usize, u32)],
    botoes: &'static [&'static str],
    firmware: Option<u16>,
}

/// Exige eixos e botões conhecidos: em outro modo a ordem muda e a leitura sairia trocada.
/// `ler` devolve um arquivo da pasta do aparelho no sysfs.
fn reconhecer(caminho: PathBuf, ler: impl Fn(&str) -> Option<String>) -> Option<Evento> {
    let campo = |arquivo: &str| ler(arquivo).map(|t| t.trim().to_owned());
    let abs = u64::from_str_radix(&campo("capabilities/abs")?, 16).ok()?;
    let tem_todos = |eixos: &[u8; 8]| eixos.iter().all(|e| abs >> e & 1 == 1);
    match campo("id/vendor")?.as_str() {
        "2dc8" if tem_todos(&EIXOS) => {
            Some(Evento { caminho, modelo: Modelo::OitoBitDo, eixos: EIXOS, extras: &[], botoes: &BOTOES[..17], firmware: None })
        }
        "045e" => {
            let eixos = [EIXOS, EIXOS_BLUETOOTH].into_iter().find(tem_todos)?;
            let teclas = campo("capabilities/key")?;
            // Sem LB e R3 nestes códigos é o Xbox original ou um firmware antigo, com os botões em outra ordem.
            if !tem_tecla(&teclas, 0x136) || !tem_tecla(&teclas, 0x13e) {
                return None;
            }
            let (extras, botoes): (&[_], &[_]) =
                if PAS.iter().any(|(codigo, _)| tem_tecla(&teclas, *codigo)) && !tem_tecla(&teclas, COPIA_DE_B) {
                    (&PAS, &BOTOES_COM_PAS)
                } else if tem_tecla(&teclas, SHARE[0].0) {
                    (&SHARE, &BOTOES_COM_SHARE)
                } else {
                    (&[], &BOTOES_DO_XBOX)
                };
            let firmware = u16::from_str_radix(&campo("id/version")?, 16)
                .ok()
                // De 0x1000 em diante é a versão inventada pelo xpadneo.
                .filter(|v| (1..0x1000).contains(v) && campo("id/product").is_some_and(|p| !XBOX_360.contains(&p.as_str())));
            Some(Evento { caminho, modelo: Modelo::Xbox, eixos, extras, botoes, firmware })
        }
        _ => None,
    }
}

/// O sysfs escreve o mapa de teclas em palavras de 64 bits, da mais alta para a mais baixa.
fn tem_tecla(mapa: &str, codigo: usize) -> bool {
    mapa.split_whitespace()
        .rev()
        .nth(codigo / 64)
        .and_then(|p| u64::from_str_radix(p, 16).ok())
        .is_some_and(|p| p >> (codigo % 64) & 1 == 1)
}

/// Onde o controle está e em qual modo.
pub enum Caminho {
    Xinput(Evento),
    Dinput(PathBuf),
}

/// O DualSense tem leitura própria, em [`hid`], e nunca é achado aqui.
pub fn achar(modelo: Modelo) -> Option<Caminho> {
    let dinput = if modelo == Modelo::OitoBitDo { achar_dinput() } else { None };
    dinput.map(Caminho::Dinput).or_else(|| achar_xinput(modelo).map(Caminho::Xinput))
}

fn achar_xinput(modelo: Modelo) -> Option<Evento> {
    fs::read_dir("/sys/class/input").ok()?.flatten().find_map(|e| {
        let nome = e.file_name();
        nome.to_str()?.strip_prefix("event")?;
        reconhecer(PathBuf::from("/dev/input").join(nome), |arquivo| fs::read_to_string(e.path().join("device").join(arquivo)).ok())
            .filter(|e| e.modelo == modelo)
    })
}

fn achar_dinput() -> Option<PathBuf> {
    fs::read_dir("/sys/class/hidraw").ok()?.flatten().find_map(|e| {
        let uevent = fs::read_to_string(e.path().join("device/uevent")).ok()?;
        let descritor = fs::read(e.path().join("device/report_descriptor")).ok()?;
        serve_dinput(&uevent, &descritor).then(|| PathBuf::from("/dev").join(e.file_name()))
    })
}

/// O aparelho pode trazer também teclado e mouse; só interessa a parte que se declara controle ou joystick.
fn serve_dinput(uevent: &str, descritor: &[u8]) -> bool {
    uevent.lines().any(|l| l.starts_with("HID_ID=") && l.ends_with(":00002DC8:00006012"))
        && (descritor.starts_with(&[5, 1, 9, 5]) || descritor.starts_with(&[5, 1, 9, 4]))
}

pub struct Gamepad(Modo);

enum Modo {
    X(Xinput),
    D(Dinput),
}

impl Gamepad {
    pub fn abrir(caminho: &Caminho) -> Result<Self> {
        Ok(Self(match caminho {
            Caminho::Xinput(c) => Modo::X(Xinput::abrir(c)?),
            Caminho::Dinput(c) => Modo::D(Dinput::abrir(c)?),
        }))
    }

    pub fn modelo(&self) -> Modelo {
        match &self.0 {
            Modo::X(x) => x.evento.modelo,
            Modo::D(_) => Modelo::OitoBitDo,
        }
    }

    /// Só o D-input manda bateria e movimento.
    pub fn completo(&self) -> bool {
        matches!(self.0, Modo::D(_))
    }

    pub fn botoes(&self) -> &'static [&'static str] {
        match &self.0 {
            Modo::X(x) => x.evento.botoes,
            Modo::D(_) => &BOTOES,
        }
    }

    pub fn firmware(&self) -> Option<u16> {
        match &self.0 {
            Modo::X(x) => x.evento.firmware,
            Modo::D(_) => None,
        }
    }

    /// Evdev por onde se acha o canal de configuração, que só existe no 8BitDo em X-input.
    pub fn evento(&self) -> Option<&Path> {
        match &self.0 {
            Modo::X(x) if x.evento.modelo == Modelo::OitoBitDo => Some(&x.evento.caminho),
            _ => None,
        }
    }

    pub fn ler(&mut self) -> Result<Entrada> {
        match &mut self.0 {
            Modo::X(x) => x.ler(),
            Modo::D(d) => d.ler(),
        }
    }

    pub fn vibrar(&mut self, esquerda: bool, direita: bool, duracao: Duration) -> Result<()> {
        match &mut self.0 {
            Modo::X(x) => x.vibrar(esquerda, direita, duracao),
            Modo::D(d) => d.vibrar(esquerda, direita, duracao),
        }
    }

    pub fn parar(&mut self) -> Result<()> {
        match &mut self.0 {
            Modo::X(x) => x.parar(),
            Modo::D(d) => d.parar(),
        }
    }
}

struct Dinput {
    arquivo: File,
    entrada: Entrada,
    fim_da_vibracao: Option<Instant>,
}

impl Dinput {
    fn abrir(caminho: &Path) -> Result<Self> {
        let arquivo = hid::abrir(caminho).with_context(|| format!("abrir {}", caminho.display()))?;
        Ok(Self { arquivo, entrada: Entrada::default(), fim_da_vibracao: None })
    }

    /// Esvazia a fila e fica com o relatório mais novo.
    fn ler(&mut self) -> Result<Entrada> {
        if self.fim_da_vibracao.is_some_and(|f| Instant::now() >= f) {
            self.parar()?;
        }
        let mut r = [0; 64];
        loop {
            match self.arquivo.read(&mut r) {
                Ok(0) => bail!("controle desconectado"),
                Ok(n) => self.entrada = ler_dinput(&r[..n]).unwrap_or(self.entrada),
                Err(e) if e.kind() == ErrorKind::WouldBlock => return Ok(self.entrada),
                Err(e) => return Err(e.into()),
            }
        }
    }

    fn vibrar(&mut self, esquerda: bool, direita: bool, duracao: Duration) -> Result<()> {
        self.motores(esquerda, direita)?;
        self.fim_da_vibracao = Some(Instant::now() + duracao);
        Ok(())
    }

    fn parar(&mut self) -> Result<()> {
        if self.fim_da_vibracao.take().is_some() { self.motores(false, false) } else { Ok(()) }
    }

    fn motores(&mut self, esquerda: bool, direita: bool) -> Result<()> {
        let forca = |liga: bool| if liga { 255 } else { 0 };
        self.arquivo.write_all(&[5, forca(esquerda), forca(direita), 0, 0]).context("vibrar o controle")
    }
}

/// (byte, bit) de cada botão que não é gatilho nem direcional, e a posição em [`BOTOES`].
const BITS: [(usize, u32, u32); 15] = [
    (8, 3, 0),
    (8, 0, 1),
    (8, 1, 2),
    (8, 4, 3),
    (8, 6, 4),
    (8, 7, 5),
    (9, 2, 8),
    (9, 3, 9),
    (9, 5, 10),
    (9, 6, 11),
    (9, 4, 12),
    (10, 0, 17),
    (10, 1, 18),
    (8, 5, 19),
    (8, 2, 20),
];

/// Relatório do D-input, segundo o leitor do SDL (zlib): direcional, eixos, gatilhos, botões, bateria e movimento.
fn ler_dinput(r: &[u8]) -> Option<Entrada> {
    if r.len() < 11 || ![1, 3, 4].contains(&r[0]) {
        return None;
    }
    let (r2, l2) = (r[6], r[7]);
    let mut botoes = BITS.iter().fold(0, |a, (byte, bit, posicao)| a | u32::from(r[*byte] >> bit & 1) << posicao);
    botoes |= u32::from(l2 >= GATILHO_APERTADO) << 6 | u32::from(r2 >= GATILHO_APERTADO) << 7 | direcional(r[1]) << 13;
    let mut e = Entrada {
        esquerdo: [centrado(r[2]), centrado(r[3])],
        direito: [centrado(r[4]), centrado(r[5])],
        l2,
        r2,
        botoes,
        ..Entrada::default()
    };
    // Firmware antigo manda um relatório curto, sem bateria nem movimento.
    if r.len() >= 27 {
        let i16_em = |i: usize| i16::from_le_bytes([r[i], r[i + 1]]);
        e.bateria = (r[14] & 0x7f).min(100);
        // Aqui um g vale 4096, metade do DualSense.
        e.aceleracao = [15, 17, 19].map(|i| i16_em(i).saturating_mul(2));
        e.giro = [21, 23, 25].map(i16_em);
    }
    Some(e)
}

/// O centro deste controle é 127, não o meio exato entre 0 e 255.
fn centrado(v: u8) -> f32 {
    let d = f32::from(v) - 127.0;
    if d < 0.0 { d / 127.0 } else { d / 128.0 }
}

impl Xinput {
    fn abrir(evento: &Evento) -> Result<Self> {
        let caminho = &evento.caminho;
        let arquivo = OpenOptions::new().read(true).write(true).open(caminho).with_context(|| format!("abrir {}", caminho.display()))?;
        Ok(Self { evento: evento.clone(), arquivo, efeito: -1 })
    }

    /// Pergunta o estado atual ao kernel: parado, o controle não manda evento nenhum.
    fn ler(&self) -> Result<Entrada> {
        let mut eixos = [[0; 3]; EIXOS.len()];
        for (destino, codigo) in eixos.iter_mut().zip(self.evento.eixos) {
            // SAFETY: `input_absinfo` só tem inteiros, então zerada é válida.
            let mut info: libc::input_absinfo = unsafe { std::mem::zeroed() };
            // SAFETY: o pedido leva o tamanho exato de `info`, exclusiva durante a chamada.
            let r = unsafe { libc::ioctl(self.arquivo.as_raw_fd(), pedido(LER, 0x40 + codigo, size_of_val(&info)), &raw mut info) };
            conferir(r)?;
            *destino = [info.value, info.minimum, info.maximum];
        }
        let mut teclas = [0_u8; 96];
        // SAFETY: o pedido leva o tamanho exato de `teclas`, exclusiva durante a chamada.
        conferir(unsafe { libc::ioctl(self.arquivo.as_raw_fd(), pedido(LER, 0x18, teclas.len()), teclas.as_mut_ptr()) })?;
        Ok(montar(&eixos, &teclas, self.evento.extras))
    }

    /// O kernel desliga os motores sozinho no fim de `duracao`.
    fn vibrar(&mut self, esquerda: bool, direita: bool, duracao: Duration) -> Result<()> {
        // SAFETY: `ff_effect` só tem inteiros, então zerada é válida.
        let mut e: libc::ff_effect = unsafe { std::mem::zeroed() };
        e.type_ = 0x50; // FF_RUMBLE
        e.id = self.efeito;
        e.replay.length = u16::try_from(duracao.as_millis()).unwrap_or(u16::MAX);
        let forca = |liga: bool| if liga { u16::MAX } else { 0 };
        // A união começa pelos dois motores: o forte, à esquerda, e o fraco.
        let mut motores = [0; 8];
        motores[..2].copy_from_slice(&forca(esquerda).to_ne_bytes());
        motores[2..4].copy_from_slice(&forca(direita).to_ne_bytes());
        e.u[0] = u64::from_ne_bytes(motores);
        // SAFETY: o pedido leva o tamanho exato de `e`, exclusiva durante a chamada.
        conferir(unsafe { libc::ioctl(self.arquivo.as_raw_fd(), pedido(ESCREVER, 0x80, size_of_val(&e)), &raw mut e) })
            .context("preparar a vibração")?;
        self.efeito = e.id;
        self.tocar(1)
    }

    /// Só manda parar: reenviar o efeito antes faria o kernel esquecer que ele está tocando e o motor ficaria ligado.
    fn parar(&mut self) -> Result<()> {
        if self.efeito < 0 { Ok(()) } else { self.tocar(0) }
    }

    fn tocar(&mut self, vezes: i32) -> Result<()> {
        // `input_event`: hora (ignorada), EV_FF, número do efeito e quantas vezes tocar.
        let mut evento = vec![0; size_of::<libc::timeval>()];
        evento.extend(0x15_u16.to_ne_bytes());
        evento.extend(self.efeito.to_ne_bytes());
        evento.extend(vezes.to_ne_bytes());
        self.arquivo.write_all(&evento).context("vibrar o controle")
    }
}

fn conferir(retorno: libc::c_int) -> std::io::Result<()> {
    if retorno < 0 { Err(std::io::Error::last_os_error()) } else { Ok(()) }
}

/// Junta eixos (valor, mínimo, máximo) e o mapa de teclas no formato comum.
#[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "fração em 0..=1")]
fn montar(eixos: &[[i32; 3]; EIXOS.len()], teclas: &[u8; 96], extras: &[(usize, u32)]) -> Entrada {
    let fracao = |i: usize| {
        let [v, min, max] = eixos[i].map(f64::from);
        if max > min { ((v - min) / (max - min)).clamp(0.0, 1.0) } else { 0.0 }
    };
    let lado = |i: usize| (fracao(i) * 2.0 - 1.0) as f32;
    let (l2, r2) = ((fracao(2) * 255.0).round() as u8, (fracao(5) * 255.0).round() as u8);
    let mut botoes = 0;
    let mut liga = |bit: u32, sim: bool| botoes |= u32::from(sim) << bit;
    for &(codigo, bit) in TECLAS.iter().chain(&TECLAS_ANTIGAS).chain(extras) {
        liga(bit, teclas[codigo / 8] >> (codigo % 8) & 1 == 1);
    }
    liga(6, l2 >= GATILHO_APERTADO);
    liga(7, r2 >= GATILHO_APERTADO);
    let ([horizontal, ..], [vertical, ..]) = (eixos[6], eixos[7]);
    liga(13, vertical < 0);
    liga(14, horizontal > 0);
    liga(15, vertical > 0);
    liga(16, horizontal < 0);
    Entrada { esquerdo: [lado(0), lado(1)], direito: [lado(3), lado(4)], l2, r2, botoes, ..Entrada::default() }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SOLTO: [[i32; 3]; 8] = {
        let (a, g, d) = ([0, -32768, 32767], [0, 0, 255], [0, -1, 1]);
        [a, a, g, a, a, g, d, d]
    };

    fn nomes(e: &Entrada) -> Vec<&'static str> {
        BOTOES.iter().enumerate().filter(|(i, _)| e.botoes >> i & 1 == 1).map(|(_, b)| *b).collect()
    }

    #[test]
    fn solto_fica_no_centro_e_sem_botao() {
        let e = montar(&SOLTO, &[0; 96], &[]);
        assert!(e.esquerdo.iter().chain(&e.direito).all(|v| v.abs() < 0.001), "{e:?}");
        assert_eq!((e.l2, e.r2, e.botoes), (0, 0, 0));
    }

    #[test]
    fn cada_tecla_do_kernel_vira_o_botao_certo() {
        for (codigo, quer) in [
            (0x130, "A"),
            (0x131, "B"),
            (0x133, "X"),
            (0x134, "Y"),
            (0x136, "LB"),
            (0x137, "RB"),
            (0x13a, "Menos (−)"),
            (0x13b, "Mais (+)"),
            (0x13c, "Home"),
            (0x13d, "L3"),
            (0x13e, "R3"),
        ] {
            let mut teclas = [0; 96];
            teclas[codigo / 8] = 1 << (codigo % 8);
            assert_eq!(nomes(&montar(&SOLTO, &teclas, &[])), [quer], "{codigo:#x}");
        }
    }

    #[test]
    fn eixos_viram_analogicos_gatilhos_e_direcional() {
        let mut eixos = SOLTO;
        (eixos[0][0], eixos[4][0], eixos[2][0], eixos[5][0], eixos[6][0], eixos[7][0]) = (32767, -32768, 255, 10, -1, -1);
        let e = montar(&eixos, &[0; 96], &[]);
        assert_eq!((e.esquerdo[0], e.direito[1], e.l2, e.r2), (1.0, -1.0, 255, 10));
        assert_eq!(nomes(&e), ["LT", "Cima", "Esquerda"]);
    }

    /// Mapa de teclas como o sysfs escreve.
    fn mapa(codigos: &[usize]) -> String {
        let mut palavras = [0_u64; 12];
        for c in codigos {
            palavras[11 - c / 64] |= 1 << (c % 64);
        }
        palavras.map(|p| format!("{p:x}")).join(" ")
    }

    fn visto(fabricante: &str, produto: &str, versao: &str, abs: &str, teclas: &str) -> Option<Evento> {
        reconhecer(PathBuf::from("/dev/input/event9"), |arquivo| {
            let texto = match arquivo {
                "id/vendor" => fabricante,
                "id/product" => produto,
                "id/version" => versao,
                "capabilities/abs" => abs,
                "capabilities/key" => teclas,
                _ => return None,
            };
            Some(format!("{texto}\n"))
        })
    }

    #[test]
    fn so_serve_8bitdo_com_os_eixos_do_x_input() {
        assert_eq!(visto("2dc8", "310b", "0114", "3003f", "0").unwrap().modelo, Modelo::OitoBitDo);
        assert!(visto("2dc8", "310b", "0114", "100000000", "0").is_none(), "teclado que vem junto");
        assert!(visto("054c", "0ce6", "0100", "3003f", "0").is_none(), "DualSense tem leitura própria");
    }

    #[test]
    fn xbox_e_reconhecido_no_cabo_e_no_bluetooth() {
        let comuns: Vec<usize> = TECLAS.iter().map(|(c, _)| *c).collect();
        let com = |extras: &[usize]| mapa(&[&comuns, extras].concat());
        for (nome, produto, versao, abs, teclas, eixos, botoes, firmware) in [
            ("Series no cabo", "0b12", "0517", "3003f", com(&[0xa7]), EIXOS, 18, Some(0x517)),
            ("Series no Bluetooth", "0b13", "0523", "30627", com(&[0xa7]), EIXOS_BLUETOOTH, 18, Some(0x523)),
            ("One S", "02ea", "0408", "3003f", com(&[]), EIXOS, 17, Some(0x408)),
            ("Elite 2", "0b00", "0511", "3003f", com(&[0x224, 0x225, 0x226, 0x227]), EIXOS, 21, Some(0x511)),
            ("Elite 2 em kernel antigo", "0b00", "0511", "3003f", com(&[0x2c4, 0x2c5, 0x2c6, 0x2c7]), EIXOS, 21, Some(0x511)),
            ("360", "028e", "0114", "3003f", com(&[]), EIXOS, 17, None),
            ("Receptor do 360", "02a1", "0100", "3003f", com(&[0x2c0, 0x2c1, 0x2c2, 0x2c3]), EIXOS, 17, None),
            ("Elite 2 antigo", "0b05", "0902", "30627", com(&(0x2c0..0x2cf).collect::<Vec<_>>()), EIXOS_BLUETOOTH, 17, Some(0x902)),
            ("xpadneo", "02fd", "1130", "3003f", com(&[]), EIXOS, 17, None),
        ] {
            let e = visto("045e", produto, versao, abs, &teclas).expect(nome);
            assert_eq!((e.modelo, e.eixos, e.botoes.len(), e.firmware), (Modelo::Xbox, eixos, botoes, firmware), "{nome}");
        }
        assert!(visto("045e", "02e0", "0903", "3003f", &mapa(&(0x130..0x13a).collect::<Vec<_>>())).is_none(), "botões em outra ordem");
        assert!(visto("045e", "07a5", "0111", "100000000", &com(&[])).is_none(), "teclado da Microsoft");
    }

    #[test]
    fn extras_do_xbox_viram_o_botao_certo() {
        for (extras, botoes, codigo, quer) in [
            (&SHARE[..], &BOTOES_COM_SHARE[..], 0xa7, "Share"),
            (&PAS, &BOTOES_COM_PAS, 0x225, "Pá direita de cima"),
            (&PAS, &BOTOES_COM_PAS, 0x226, "Pá esquerda de baixo"),
            (&PAS, &BOTOES_COM_PAS, 0x2c5, "Pá direita de baixo"),
            (&[], &BOTOES_DO_XBOX, 0xac, "Xbox"),
            (&[], &BOTOES_DO_XBOX, 0x13a, "View"),
        ] {
            let mut teclas = [0; 96];
            teclas[codigo / 8] = 1 << (codigo % 8);
            let apertados = montar(&SOLTO, &teclas, extras).botoes;
            assert_eq!((apertados.count_ones(), botoes[apertados.trailing_zeros() as usize]), (1, quer), "{codigo:#x}");
        }
    }

    #[test]
    fn d_input_traz_os_botoes_extras_a_bateria_e_o_movimento() {
        let mut solto = [0; 34];
        (solto[0], solto[1], solto[14]) = (4, 15, 0x80 | 0x4d);
        solto[2..6].fill(127);
        solto[19..21].copy_from_slice(&4096_i16.to_le_bytes());
        let e = ler_dinput(&solto).unwrap();
        assert_eq!((e.esquerdo, e.direito, e.botoes, e.bateria, e.aceleracao), ([0.0; 2], [0.0; 2], 0, 77, [0, 0, 8192]));
        for (byte, valor, quer) in [
            (1, 0, "Cima"),
            (1, 6, "Esquerda"),
            (7, 255, "LT"),
            (6, 255, "RT"),
            (8, 0x01, "A"),
            (8, 0x02, "B"),
            (8, 0x04, "PR"),
            (8, 0x08, "X"),
            (8, 0x10, "Y"),
            (8, 0x20, "PL"),
            (8, 0x40, "LB"),
            (8, 0x80, "RB"),
            (9, 0x04, "Menos (−)"),
            (9, 0x08, "Mais (+)"),
            (9, 0x10, "Home"),
            (9, 0x20, "L3"),
            (9, 0x40, "R3"),
            (10, 0x01, "L4"),
            (10, 0x02, "R4"),
        ] {
            let mut r = solto;
            r[byte] = valor;
            assert_eq!(nomes(&ler_dinput(&r).unwrap()), [quer], "{byte} {valor:#x}");
        }
        assert!(ler_dinput(&solto[..12]).is_some(), "firmware antigo");
        assert!(ler_dinput(&[2; 34]).is_none() && ler_dinput(&[4; 5]).is_none());
    }

    #[test]
    fn d_input_so_serve_a_parte_que_e_controle() {
        let u = "HID_ID=0003:00002DC8:00006012\nHID_NAME=x";
        assert!(serve_dinput(u, &[5, 1, 9, 5, 0xa1]));
        assert!(!serve_dinput(u, &[5, 1, 9, 6, 0xa1]), "teclado");
        assert!(!serve_dinput("HID_ID=0003:00002DC8:0000310B", &[5, 1, 9, 5]), "X-input");
    }
}
