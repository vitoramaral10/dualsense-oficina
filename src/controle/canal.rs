//! Canal de configuração do 8BitDo Ultimate 2 (`2dc8:310b`, X-input). Protocolo documentado por Miguel Sanz em
//! 8bitdo-ultimate2-linux (MIT; aviso em `LICENCAS.md`). Só entram aqui comandos conferidos por ele num controle real.
use super::configuracao::{AREA_DA_MACRO, Configuracao, Lugar, TAMANHO, crc16};
use super::hid;
use anyhow::{Context, Result, bail, ensure};
use std::fs::{self, File};
use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const RELATORIO: usize = 64;
/// Dados por pacote do registro e por pacote de macro.
const PEDACO: usize = 45;
const PEDACO_DA_MACRO: usize = 32;
const PRAZO: Duration = Duration::from_millis(500);
/// Gravar na memória permanente leva uns três segundos.
const PRAZO_DA_MEMORIA: Duration = Duration::from_secs(5);
const TENTATIVAS: u32 = 10;

const GRAVAR: u16 = 1;
const LER: u16 = 2;
const EFETIVAR: u16 = 6;
const RELATORIOS: u16 = 7;
const MUDAR_TEMA: u16 = 0x40;
const LER_TEMA: u16 = 0x41;
const INFORMACAO: u16 = 0x100;
const LER_MACRO: u16 = 0x102;
const GRAVAR_MACRO: u16 = 0x103;
const APAGAR_MACRO: u16 = 0x104;
/// Estado do controle atrás do receptor.
const ESTADO: u16 = 0x121;
const CHAVE_DE_EFETIVAR: u16 = 0x123;

pub struct Canal {
    arquivo: File,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Estado {
    /// Versão vezes cem.
    pub firmware: u16,
    /// Só o receptor informa.
    pub bateria: Option<u8>,
}

/// O hidraw de configuração do mesmo aparelho que o evdev `evento`. Recusa qualquer outro produto da 8BitDo: em modo de
/// gravação de firmware (`3208`), por exemplo, nada pode ser enviado.
pub fn achar(evento: &Path) -> Result<PathBuf> {
    let nome = evento.file_name().context("controle sem nome")?;
    let entrada = fs::canonicalize(Path::new("/sys/class/input").join(nome).join("device")).context("o controle saiu")?;
    let usb = entrada.ancestors().find(|p| p.join("idVendor").exists()).context("o controle não está no USB")?;
    let id = |arquivo: &str| fs::read_to_string(usb.join(arquivo)).unwrap_or_default().trim().to_owned();
    ensure!((id("idVendor").as_str(), id("idProduct").as_str()) == ("2dc8", "310b"), "este controle não tem canal de configuração");
    fs::read_dir("/sys/class/hidraw")?
        .flatten()
        .find(|e| {
            let aparelho = fs::canonicalize(e.path().join("device")).unwrap_or_default();
            // Página de uso 0xFF7A, reservada à 8BitDo.
            aparelho.starts_with(usb) && fs::read(aparelho.join("report_descriptor")).is_ok_and(|d| d.starts_with(&[0x06, 0x7a, 0xff]))
        })
        .map(|e| Path::new("/dev").join(e.file_name()))
        .context("não achei o canal de configuração do controle")
}

struct Quadro<'a> {
    comando: u16,
    sub: u16,
    tamanho: usize,
    total: usize,
    inicio: usize,
    dados: &'a [u8],
}

fn montar(q: &Quadro) -> [u8; RELATORIO] {
    let mut p = [0; RELATORIO];
    let curto = |v: usize| u16::try_from(v).unwrap_or_default().to_le_bytes();
    let longo = |v: usize| u32::try_from(v).unwrap_or_default().to_le_bytes();
    // Leitura vai com os dados zerados e a soma deles; comando sem dados vai com a soma zerada.
    let mut dados = q.dados.to_vec();
    dados.resize(q.tamanho, 0);
    let soma = if q.tamanho == 0 { 0 } else { crc16(&dados) };
    p[..2].copy_from_slice(&[0x81, 4]);
    p[2..4].copy_from_slice(&q.comando.to_le_bytes());
    p[4..6].copy_from_slice(&q.sub.to_le_bytes());
    p[6..8].copy_from_slice(&curto(q.tamanho));
    p[8..10].copy_from_slice(&soma.to_le_bytes());
    p[10..14].copy_from_slice(&longo(q.total));
    p[14..18].copy_from_slice(&longo(q.inicio));
    p[18..18 + dados.len()].copy_from_slice(&dados);
    p
}

/// Tamanho informado e dados, se `r` for a resposta de `comando`.
fn resposta(r: &[u8], comando: u16) -> Option<(usize, &[u8])> {
    let [a, b] = comando.to_le_bytes();
    if r.len() < 18 || r[..6] != [2, 4, 4, 0, a, b] {
        return None;
    }
    let n = usize::from(u16::from_le_bytes([r[6], r[7]]));
    Some((n, &r[18..r.len().min(18 + n)]))
}

impl Canal {
    /// O evdev do mesmo controle precisa estar aberto: sem alguém lendo, o firmware não atende este canal.
    pub fn abrir(caminho: &Path) -> std::io::Result<Self> {
        Ok(Self { arquivo: hid::abrir(caminho)? })
    }

    fn receber(&mut self) -> Result<Option<Vec<u8>>> {
        let mut r = [0; RELATORIO];
        match self.arquivo.read(&mut r) {
            Ok(0) => bail!("controle desconectado"),
            Ok(n) => Ok(Some(r[..n].to_vec())),
            Err(e) if e.kind() == ErrorKind::WouldBlock => Ok(None),
            Err(e) => Err(e).context("ler a resposta do controle"),
        }
    }

    /// Manda o pacote e devolve o primeiro relatório que responde a `comando`. Descarta antes os atrasados, que
    /// confundiriam a conta.
    fn trocar(&mut self, pacote: &[u8], comando: u16, prazo: Duration) -> Result<Option<Vec<u8>>> {
        while self.receber()?.is_some() {}
        self.arquivo.write_all(pacote).context("falar com o controle")?;
        let fim = Instant::now() + prazo;
        loop {
            let resta = fim.saturating_duration_since(Instant::now());
            if resta.is_zero() {
                return Ok(None);
            }
            if hid::esperar(&self.arquivo, resta)?
                && let Some(r) = self.receber()?
                && resposta(&r, comando).is_some()
            {
                return Ok(Some(r));
            }
        }
    }

    /// Comando sem dados; devolve os dados da resposta.
    fn comandar(&mut self, comando: u16, sub: u16, prazo: Duration) -> Result<Option<Vec<u8>>> {
        let mut pacote = montar(&Quadro { comando, sub, tamanho: 0, total: 0, inicio: 0, dados: &[] });
        if [MUDAR_TEMA, LER_TEMA].contains(&comando) {
            // Os comandos das luzes foram conferidos com a soma de "nenhum dado", e não com zero.
            pacote[8..10].copy_from_slice(&crc16(&[]).to_le_bytes());
        }
        let r = self.trocar(&pacote, comando, prazo)?;
        Ok(r.and_then(|r| resposta(&r, comando).map(|(_, d)| d.to_vec())))
    }

    fn ler(&mut self, comando: u16, sub: u16, base: usize, total: usize, pedaco: usize) -> Result<Vec<u8>> {
        let mut lido = Vec::with_capacity(total);
        let mut falhas = 0;
        while lido.len() < total {
            let tamanho = pedaco.min(total - lido.len());
            let q = Quadro { comando, sub, tamanho, total, inicio: base + lido.len(), dados: &[] };
            let r = self.trocar(&montar(&q), comando, PRAZO)?;
            match r.as_deref().and_then(|r| resposta(r, comando)) {
                Some((n, dados)) if n > 0 && n <= tamanho && dados.len() == n => {
                    lido.extend(dados);
                    falhas = 0;
                }
                _ => {
                    falhas += 1;
                    ensure!(falhas < TENTATIVAS, "o controle parou de responder à leitura");
                }
            }
        }
        Ok(lido)
    }

    fn gravar(&mut self, comando: u16, sub: u16, base: usize, total: usize, dados: &[u8], pedaco: usize) -> Result<()> {
        let mut feito = 0;
        let mut falhas = 0;
        while feito < dados.len() {
            let parte = &dados[feito..dados.len().min(feito + pedaco)];
            let q = Quadro { comando, sub, tamanho: parte.len(), total, inicio: base + feito, dados: parte };
            let r = self.trocar(&montar(&q), comando, PRAZO)?;
            match r.as_deref().and_then(|r| resposta(r, comando)) {
                Some((n, _)) if n > 0 && n <= parte.len() => {
                    feito += n;
                    falhas = 0;
                }
                _ => {
                    falhas += 1;
                    ensure!(falhas < TENTATIVAS, "o controle parou de aceitar a gravação");
                }
            }
        }
        std::thread::sleep(Duration::from_millis(100));
        self.comandar(EFETIVAR, CHAVE_DE_EFETIVAR, PRAZO_DA_MEMORIA)?.context("o controle não confirmou a gravação")?;
        Ok(())
    }

    /// Versão e bateria do controle; no cabo, ou se ele não informar, só a versão.
    pub fn estado(&mut self) -> Result<Option<Estado>> {
        let mut pergunta = [0; RELATORIO];
        pergunta[..7].copy_from_slice(&[0x81, 4, 0x21, 1, 0, 0, 6]);
        // A resposta do receptor não segue o tamanho do cabeçalho: bateria no byte 18 e versão nos dois seguintes.
        if let Some(r) = self.trocar(&pergunta, ESTADO, PRAZO)?
            && r.len() > 20
        {
            return Ok(Some(Estado { firmware: u16::from_le_bytes([r[19], r[20]]), bateria: Some(r[18].min(100)) }));
        }
        let r = self.comandar(INFORMACAO, 0, PRAZO)?;
        Ok(r.and_then(|d| Some(Estado { firmware: u16::from_le_bytes([*d.first()?, *d.get(1)?]), bateria: None })))
    }

    /// Tema das luzes em uso: vale para todos os perfis.
    pub fn tema(&mut self) -> Result<Option<u8>> {
        Ok(self.comandar(LER_TEMA, 0, PRAZO)?.and_then(|d| d.first().copied()))
    }

    pub fn mudar_tema(&mut self, tema: u8) -> Result<()> {
        self.comandar(MUDAR_TEMA, u16::from(tema), PRAZO)?.context("o controle não confirmou as luzes")?;
        Ok(())
    }

    pub fn ler_configuracao(&mut self) -> Result<Configuracao> {
        let mut c = Configuracao::nova(self.ler(LER, 0, 0, TAMANHO, PEDACO)?)?;
        for lugar in c.lugares_com_macro() {
            let passos = self.ler_macro(lugar, c.tamanho_dos_passos(lugar))?;
            c.guardar_passos(lugar, passos);
        }
        Ok(c)
    }

    fn ler_macro(&mut self, lugar: Lugar, tamanho: usize) -> Result<Vec<u8>> {
        self.ler(LER_MACRO, sub_da_macro(lugar), inicio_da_macro(lugar), tamanho, PEDACO_DA_MACRO)
    }

    /// Leva o controle de `atual` para `nova`, relendo cada parte para conferir. Devolve o que ficou nele.
    pub fn gravar_configuracao(&mut self, atual: &Configuracao, nova: &Configuracao) -> Result<Configuracao> {
        nova.conferir()?;
        let trocadas: Vec<_> = nova.macros().iter().filter(|(l, p)| atual.macros().get(l) != Some(p)).map(|(l, _)| *l).collect();
        // Passos pela metade fariam o controle apertar tudo de uma vez: a macro fica escondida até eles estarem certos.
        let mut no_controle = self.gravar_registro(atual, atual.sem_passos(&trocadas))?;
        for lugar in trocadas {
            let passos = &nova.macros()[&lugar];
            self.gravar_macro(lugar, passos)?;
            ensure!(self.ler_macro(lugar, passos.len())? == *passos, "a macro lida de volta não é a que foi gravada");
        }
        no_controle = self.gravar_registro(&no_controle, nova.clone())?;
        Ok(no_controle)
    }

    /// Cala os botões só enquanto grava, como o programa oficial, e volta a ouvi-los antes de reler, mesmo com erro.
    fn sem_relatorios(&mut self, gravar: impl FnOnce(&mut Self) -> Result<()>) -> Result<()> {
        self.comandar(RELATORIOS, 0, PRAZO)?;
        let feito = gravar(self);
        // O controle ainda pode estar ocupado com a memória e perder o primeiro pedido.
        let mut religou = false;
        for _ in 0..TENTATIVAS {
            religou = self.comandar(RELATORIOS, 1, PRAZO)?.is_some();
            if religou {
                break;
            }
        }
        feito?;
        ensure!(religou, "o controle pode ter ficado sem mandar os botões: desligue e ligue de novo");
        Ok(())
    }

    fn gravar_registro(&mut self, atual: &Configuracao, mut nova: Configuracao) -> Result<Configuracao> {
        nova.copiar_ativo(atual);
        let Some(trecho) = nova.trecho_a_gravar(atual) else { return Ok(nova) };
        self.sem_relatorios(|c| c.gravar(GRAVAR, 0, trecho.start, TAMANHO, &nova.registro()[trecho.clone()], PEDACO))?;
        let lido = self.ler(LER, 0, 0, TAMANHO, PEDACO)?;
        let mut conferido = nova.clone();
        // O botão de perfil pode ter sido apertado no meio.
        conferido.copiar_ativo(&Configuracao::nova(lido.clone())?);
        ensure!(lido[trecho.clone()] == conferido.registro()[trecho], "a configuração lida de volta não é a que foi gravada");
        Ok(conferido)
    }

    fn gravar_macro(&mut self, lugar: Lugar, passos: &[u8]) -> Result<()> {
        let (sub, base) = (sub_da_macro(lugar), inicio_da_macro(lugar));
        // Ao apagar, o tamanho da área ocupa os campos de tamanho e soma.
        let mut apagar = montar(&Quadro { comando: APAGAR_MACRO, sub, tamanho: 0, total: 0, inicio: base, dados: &[] });
        apagar[6..10].copy_from_slice(&AREA_DA_MACRO.to_le_bytes());
        let mut dados = passos.to_vec();
        dados.resize(dados.len().next_multiple_of(PEDACO_DA_MACRO), 0xff);
        self.sem_relatorios(|c| {
            c.trocar(&apagar, APAGAR_MACRO, PRAZO_DA_MEMORIA)?.context("o controle não apagou a macro antiga")?;
            c.gravar(GRAVAR_MACRO, sub, base, base + dados.len(), &dados, PEDACO_DA_MACRO)
        })
    }
}

/// Sempre a área do X-input (3): a do modo 1 guarda também os pareamentos Bluetooth, e o modo 0 estraga os passos.
fn sub_da_macro((perfil, _): Lugar) -> u16 {
    3 << 8 | u16::try_from(perfil).unwrap_or_default()
}

fn inicio_da_macro((_, i): Lugar) -> usize {
    i * AREA_DA_MACRO as usize
}

#[cfg(test)]
mod tests {
    use super::super::configuracao::tests::{PASSO, de_fabrica};
    use super::super::configuracao::{ANALOGICOS, Macro};
    use super::*;
    use std::os::fd::OwnedFd;
    use std::os::unix::net::UnixDatagram;
    use std::sync::{Arc, Mutex};

    /// Firmware de mentira: responde como o controle, com a mesma memória que só se grava apagando antes.
    struct Falso {
        registro: Vec<u8>,
        pendente: Vec<u8>,
        passos: Vec<u8>,
        /// Comando e sub de tudo que chegou.
        pedidos: Vec<(u16, u16)>,
        /// Ignora os próximos pedidos.
        surdo: usize,
        /// Guarda outra coisa ao efetivar.
        estraga: bool,
        nunca_efetiva: bool,
        relatorios: bool,
    }

    fn ligar(registro: &[u8]) -> (Canal, Arc<Mutex<Falso>>) {
        let (nosso, dele) = UnixDatagram::pair().unwrap();
        nosso.set_nonblocking(true).unwrap();
        let falso = Falso {
            registro: registro.to_vec(),
            pendente: registro.to_vec(),
            passos: vec![0xff; 3 * 4 * 4096],
            pedidos: vec![],
            surdo: 0,
            estraga: false,
            nunca_efetiva: false,
            relatorios: true,
        };
        let falso = Arc::new(Mutex::new(falso));
        let memoria = Arc::clone(&falso);
        std::thread::spawn(move || {
            let mut p = [0; RELATORIO];
            while dele.recv(&mut p).is_ok_and(|n| n > 0) {
                if let Some(r) = memoria.lock().unwrap().atender(&p) {
                    let _ = dele.send(&r);
                }
            }
        });
        (Canal { arquivo: File::from(OwnedFd::from(nosso)) }, falso)
    }

    impl Falso {
        fn atender(&mut self, p: &[u8; RELATORIO]) -> Option<Vec<u8>> {
            let curto = |i: usize| u16::from_le_bytes([p[i], p[i + 1]]);
            let longo = |i: usize| u32::from_le_bytes([p[i], p[i + 1], p[i + 2], p[i + 3]]) as usize;
            assert_eq!(p[..2], [0x81, 4], "só este tipo de pedido pode sair");
            let (comando, sub, inicio) = (curto(2), curto(4), longo(14));
            self.pedidos.push((comando, sub));
            if self.surdo > 0 {
                self.surdo -= 1;
                return None;
            }
            let n = usize::from(curto(6));
            let area = |inicio: usize| usize::from(sub & 0xff) * 4 * 4096 + inicio;
            let mut dados = vec![];
            let mut aceito = 0;
            match comando {
                INFORMACAO => dados = vec![110, 0, 0, 0, 0x12, 0x60],
                LER => {
                    assert!(self.relatorios, "a leitura acontece com os botões ligados");
                    dados = self.registro[inicio..inicio + n].to_vec();
                }
                GRAVAR => {
                    assert_eq!(curto(8), crc16(&p[18..18 + n]));
                    self.pendente[inicio..inicio + n].copy_from_slice(&p[18..18 + n]);
                    aceito = n;
                }
                EFETIVAR => {
                    assert_eq!(sub, CHAVE_DE_EFETIVAR);
                    if self.nunca_efetiva {
                        return None;
                    }
                    // Ocupado com a memória: perde os dois pedidos seguintes.
                    self.surdo = 2;
                    self.registro.clone_from(&self.pendente);
                    if self.estraga {
                        self.registro[156] ^= 0xff;
                    }
                }
                RELATORIOS => self.relatorios = sub == 1,
                LER_TEMA => dados = vec![3],
                LER_MACRO => dados = self.passos[area(inicio)..area(inicio) + n].to_vec(),
                GRAVAR_MACRO => {
                    assert_eq!(sub >> 8, 3);
                    for (velho, novo) in self.passos[area(inicio)..].iter_mut().zip(&p[18..18 + n]) {
                        *velho &= novo;
                    }
                    aceito = n;
                }
                APAGAR_MACRO => {
                    assert_eq!((sub >> 8, longo(6)), (3, 4096));
                    self.passos[area(inicio)..area(inicio) + 4096].fill(0xff);
                }
                _ => return None,
            }
            let mut r = vec![2, 4, 4, 0];
            r.extend(comando.to_le_bytes());
            r.extend(u16::try_from(dados.len().max(aceito)).unwrap().to_le_bytes());
            r.resize(18, 0);
            r.extend(dados);
            r.resize(RELATORIO, 0);
            Some(r)
        }
    }

    fn com_macro(botao: u32, passos: usize) -> Configuracao {
        let mut c = de_fabrica();
        c.completar(1);
        c.mudar_macro((1, 1), Macro { botao, vezes: 1, intervalo: 0 });
        c.trocar_passos((1, 1), &vec![PASSO; passos]);
        c
    }

    #[test]
    fn quadro_segue_o_protocolo() {
        let p = montar(&Quadro { comando: GRAVAR, sub: 0, tamanho: 2, total: 1592, inicio: 300, dados: &[1, 2] });
        let [a, b] = crc16(&[1, 2]).to_le_bytes();
        assert_eq!(p[..20], [0x81, 4, 1, 0, 0, 0, 2, 0, a, b, 0x38, 6, 0, 0, 44, 1, 0, 0, 1, 2]);
        assert_eq!(resposta(&[2, 4, 4, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0], LER), None, "resposta de outro comando");
    }

    #[test]
    fn le_grava_e_confere_registro_e_macro() {
        let antes = de_fabrica();
        let (mut sut, falso) = ligar(antes.registro());
        falso.lock().unwrap().surdo = 2;
        let lida = sut.ler_configuracao().unwrap();
        assert_eq!(lida, antes);
        let nova = com_macro(0x200_0000, 7);
        let feito = sut.gravar_configuracao(&lida, &nova).unwrap();
        assert!(feito.igual(&nova));
        assert!(sut.ler_configuracao().unwrap().igual(&nova));
        assert!(falso.lock().unwrap().relatorios);
    }

    #[test]
    fn macro_fica_escondida_se_os_passos_falham() {
        let antiga = com_macro(0x200_0000, 7);
        let (mut sut, falso) = ligar(antiga.registro());
        let lida = sut.ler_configuracao().unwrap();
        let mut nova = lida.clone();
        nova.trocar_passos((1, 1), &[PASSO; 3]);
        // A segunda efetivação, a dos passos, falha.
        let memoria = Arc::clone(&falso);
        let vigia = std::thread::spawn(move || {
            loop {
                let mut f = memoria.lock().unwrap();
                if f.pedidos.iter().any(|(c, _)| *c == APAGAR_MACRO) {
                    f.nunca_efetiva = true;
                    return;
                }
                drop(f);
                std::thread::yield_now();
            }
        });
        assert!(sut.gravar_configuracao(&lida, &nova).is_err());
        vigia.join().unwrap();
        assert!(falso.lock().unwrap().relatorios, "os botões voltam mesmo com erro");
        assert_eq!(sut.ler_configuracao().unwrap().lugares_com_macro(), []);
    }

    #[test]
    fn sem_mudanca_nada_e_gravado() {
        let c = com_macro(0x200_0000, 2);
        let (mut sut, falso) = ligar(c.registro());
        let lida = sut.ler_configuracao().unwrap();
        sut.gravar_configuracao(&lida, &lida.clone()).unwrap();
        let f = falso.lock().unwrap();
        assert!(f.pedidos.iter().all(|(c, _)| ![GRAVAR, EFETIVAR, GRAVAR_MACRO, APAGAR_MACRO].contains(c)));
    }

    #[test]
    fn denuncia_gravacao_que_nao_ficou() {
        let mut antes = de_fabrica();
        antes.completar(0);
        let (mut sut, falso) = ligar(antes.registro());
        let lida = sut.ler_configuracao().unwrap();
        let mut nova = lida.clone();
        nova.mudar(ANALOGICOS[0][0], 0, 3);
        falso.lock().unwrap().estraga = true;
        assert!(sut.gravar_configuracao(&lida, &nova).unwrap_err().to_string().contains("lida de volta"));
        assert!(falso.lock().unwrap().relatorios);
    }

    #[test]
    fn estado_e_tema() {
        let (mut sut, _falso) = ligar(de_fabrica().registro());
        assert_eq!(sut.estado().unwrap(), Some(Estado { firmware: 110, bateria: None }));
        assert_eq!(sut.tema().unwrap(), Some(3));
    }
}
