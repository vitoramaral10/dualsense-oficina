//! Thread dona do controle: lê, mede e executa os pedidos da janela, um por vez.
use super::Modelo;
use super::backup::{self, Backup};
use super::calibracao::{Ajuste, Calibrador, Desfeito, Fase};
use super::canal::{self, Canal, Estado};
use super::configuracao::Configuracao;
use super::gamepad::{self, Gamepad};
use super::hid::{self, Achado, Dispositivo, Presenca, procurar};
use super::medidas::Medidas;
use super::relatorio::{self, Entrada, Gatilho};
use anyhow::{Context, Result, ensure};
use std::cell::RefCell;
use std::collections::HashMap;
use std::io::ErrorKind;
use std::path::Path;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, TryRecvError, channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

pub const VOLTAS_DO_ALCANCE: u32 = 4;
/// Analógico de alcance curto nunca fecha uma volta cheia; depois disso basta ter passado por todas as direções.
const ESPERA_DO_ALCANCE: Duration = Duration::from_secs(15);
const DURACAO_VIBRACAO: Duration = Duration::from_millis(1500);

#[derive(Debug, Clone)]
pub enum Pedido {
    /// Troca de controle quando há dois ligados.
    Escolher(Modelo),
    ZerarMedidas,
    Vibrar {
        esquerda: bool,
        direita: bool,
    },
    Resistencia(Gatilho, bool),
    Luz(u8, u8, u8),
    PrepararAudio,
    Iniciar(Fase),
    Avancar,
    Desfazer,
    Gravar,
    Restaurar(Ajuste),
    LerConfiguracao,
    /// Leva o 8BitDo da configuração lida para esta.
    GravarConfiguracao(Box<Configuracao>),
    /// Luzes do 8BitDo: vale na hora, para todos os perfis.
    Tema(u8),
    Sair,
}

/// O que se sabe da configuração guardada no 8BitDo.
#[derive(Debug, Clone, Default)]
pub enum Guardada {
    #[default]
    NaoLida,
    /// Lendo ou gravando: dura alguns segundos.
    Ocupada,
    SemPermissao,
    Falhou(String),
    Lida(Arc<Lida>),
}

#[derive(Debug, Clone)]
pub struct Lida {
    pub configuracao: Configuracao,
    pub estado: Option<Estado>,
    pub tema: Option<u8>,
    pub backups: Vec<(u64, Configuracao)>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Ligacao {
    #[default]
    Procurando,
    SoBluetooth,
    SemPermissao,
    Pronto,
}

pub type Ligados = [bool; Modelo::TODOS.len()];

fn ligados(dualsense: Presenca) -> Ligados {
    Modelo::TODOS.map(|m| if m == Modelo::DualSense { dualsense.alguma() } else { gamepad::achar(m).is_some() })
}

/// O que a janela desenha a cada quadro.
#[derive(Debug, Clone, Default)]
pub struct Foto {
    pub ligacao: Ligacao,
    pub modelo: Modelo,
    /// Quais modelos estão ligados, na ordem de [`Modelo::TODOS`].
    pub ligados: Ligados,
    /// Nome dos botões que o controle manda neste modo; a posição é o bit em `Entrada::botoes`.
    pub botoes: &'static [&'static str],
    /// Tem bateria e sensor de movimento.
    pub sensores: bool,
    /// No DualSense, a versão de atualização que a Sony publica; no Xbox, a que ele informa pelo cabo ou Bluetooth.
    pub firmware: Option<u16>,
    pub entrada: Entrada,
    pub medidas: Medidas,
    pub fase: Fase,
    /// O passo atual já pode avançar.
    pub pode_avancar: bool,
    pub pendente: bool,
    pub backups: Vec<Backup>,
    pub guardada: Guardada,
}

pub enum Aviso {
    Feito(String),
    Erro(String),
}

pub struct Trabalhador {
    pedidos: Sender<Pedido>,
    foto: Arc<Mutex<Foto>>,
    thread: RefCell<Option<JoinHandle<()>>>,
}

/// Um panic alheio não invalida a foto, que é regravada inteira.
fn trancar(foto: &Mutex<Foto>) -> MutexGuard<'_, Foto> {
    foto.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Trabalhador {
    pub fn iniciar(avisos: Sender<Aviso>) -> Self {
        let (pedidos, rx) = channel();
        let foto = Arc::new(Mutex::new(Foto::default()));
        let dela = Arc::clone(&foto);
        let thread = std::thread::spawn(move || rodar(&rx, &dela, &avisos));
        Self { pedidos, foto, thread: RefCell::new(Some(thread)) }
    }

    pub fn pedir(&self, p: Pedido) {
        // Só falha se a thread já terminou, no fechamento.
        let _ = self.pedidos.send(p);
    }

    pub fn foto(&self) -> Foto {
        trancar(&self.foto).clone()
    }

    /// Espera a thread soltar motores e gatilhos e cancelar calibração pela metade.
    pub fn encerrar(&self) {
        self.pedir(Pedido::Sair);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// Por que uma sessão terminou.
enum Fim {
    Fechou,
    Sumiu,
    Trocou(Modelo),
}

fn rodar(pedidos: &Receiver<Pedido>, foto: &Mutex<Foto>, avisos: &Sender<Aviso>) {
    let mut ultimo_erro = String::new();
    // Sobrevive a reconexões: um cabo frouxo não pode apagar o Desfazer.
    let mut calibradores: HashMap<String, Calibrador> = HashMap::new();
    let mut escolhido = None;
    let mut falhou_antes = false;
    loop {
        let dualsense = hid::presenca();
        let ligados = ligados(dualsense);
        if let Some(modelo) = gamepad_da_vez(escolhido, dualsense, ligados)
            && let Some(caminho) = gamepad::achar(modelo)
        {
            // Calibração interrompida pela queda do cabo: o DualSense precisa ser desfeito assim que voltar.
            // Quem escolheu este gamepad à mão fica nele.
            let interrompida = escolhido != Some(modelo) && calibradores.values().any(|c| c.fase() != Fase::Livre);
            let fim = Gamepad::abrir(&caminho).map(|g| rodar_gamepad(g, interrompida, pedidos, foto, avisos));
            let falhou = fim.is_err();
            let mut ligacao = Ligacao::Procurando;
            match fim {
                Ok(Fim::Fechou) => return,
                Ok(Fim::Trocou(m)) => {
                    escolhido = Some(m);
                    continue;
                }
                Ok(Fim::Sumiu) => ultimo_erro.clear(),
                // Logo depois de ligar, o udev ainda pode não ter liberado o acesso.
                Err(_) if !falhou_antes => {}
                Err(_) if matches!(caminho, gamepad::Caminho::Dinput(_)) => ligacao = Ligacao::SemPermissao,
                Err(e) => avisar_uma_vez(&e, &mut ultimo_erro, avisos),
            }
            falhou_antes = falhou;
            *trancar(foto) = Foto { ligacao, modelo, ligados, ..Foto::default() };
            if aguardar(pedidos, &mut escolhido) {
                return;
            }
            continue;
        }
        let ligacao = match procurar() {
            Ok(Achado::Aberto(d)) => {
                ultimo_erro.clear();
                escolhido = Some(Modelo::DualSense);
                let endereco = d.endereco.clone();
                let mut sessao = Sessao::nova(d, calibradores.remove(&endereco).unwrap_or_default());
                if let Err(e) = sessao.calibrador.reconectar(&mut sessao.controle) {
                    let _ = avisos.send(Aviso::Erro(format!("não consegui retomar a calibração pendente: {e:#}")));
                }
                let fim = sessao.rodar(pedidos, foto, avisos);
                calibradores.insert(endereco, sessao.calibrador);
                match fim {
                    Fim::Fechou => return,
                    Fim::Sumiu => Ligacao::Procurando,
                    Fim::Trocou(m) => {
                        escolhido = Some(m);
                        continue;
                    }
                }
            }
            Ok(Achado::Nenhum) => Ligacao::Procurando,
            Ok(Achado::SoBluetooth) => Ligacao::SoBluetooth,
            Ok(Achado::SemPermissao) => Ligacao::SemPermissao,
            Err(e) => {
                avisar_uma_vez(&e, &mut ultimo_erro, avisos);
                Ligacao::Procurando
            }
        };
        *trancar(foto) = Foto { ligacao, ligados, ..Foto::default() };
        if aguardar(pedidos, &mut escolhido) {
            return;
        }
    }
}

/// Sem escolha do usuário, vence o controle que dá para usar: o DualSense só serve no cabo. `None` deixa a vez com ele.
fn gamepad_da_vez(escolhido: Option<Modelo>, dualsense: Presenca, ligados: Ligados) -> Option<Modelo> {
    let mut gamepads = Modelo::TODOS.into_iter().zip(ligados).filter(|(m, sim)| *sim && *m != Modelo::DualSense).map(|(m, _)| m);
    match escolhido {
        Some(Modelo::DualSense) if dualsense.alguma() => None,
        Some(m) if gamepads.clone().any(|g| g == m) => Some(m),
        _ if dualsense.cabo => None,
        _ => gamepads.next(),
    }
}

fn avisar_uma_vez(e: &anyhow::Error, ultimo: &mut String, avisos: &Sender<Aviso>) {
    let erro = format!("{e:#}");
    if erro != *ultimo {
        let _ = avisos.send(Aviso::Erro(erro.clone()));
        *ultimo = erro;
    }
}

/// Um segundo entre as buscas, ou até escolherem outro controle. Devolve `true` quando a janela fechou.
fn aguardar(pedidos: &Receiver<Pedido>, escolhido: &mut Option<Modelo>) -> bool {
    let ate = Instant::now() + Duration::from_secs(1);
    while let Some(falta) = ate.checked_duration_since(Instant::now()) {
        match pedidos.recv_timeout(falta) {
            Ok(Pedido::Sair) | Err(RecvTimeoutError::Disconnected) => return true,
            Ok(Pedido::Escolher(m)) => {
                *escolhido = Some(m);
                return false;
            }
            Ok(_) | Err(RecvTimeoutError::Timeout) => {}
        }
    }
    false
}

/// Abre o canal só pelo tempo de `usar`. O evdev de `g` segue aberto, como o firmware exige.
fn com_canal<T>(evento: Option<&Path>, usar: impl FnOnce(&mut Canal) -> Result<T>) -> Result<T> {
    let caminho = canal::achar(evento.context("no modo D-input não há canal de configuração")?)?;
    let mut c = Canal::abrir(&caminho).with_context(|| format!("abrir {}", caminho.display()))?;
    usar(&mut c)
}

fn ler_guardada(evento: Option<&Path>) -> Guardada {
    let lida = com_canal(evento, |c| {
        let configuracao = c.ler_configuracao()?;
        Ok(Lida { configuracao, estado: c.estado()?, tema: c.tema()?, backups: backup::listar_configuracoes(&backup::pasta()?) })
    });
    match lida {
        Ok(l) => Guardada::Lida(Arc::new(l)),
        Err(e) if e.downcast_ref::<std::io::Error>().is_some_and(|e| e.kind() == ErrorKind::PermissionDenied) => Guardada::SemPermissao,
        Err(e) => Guardada::Falhou(format!("{e:#}")),
    }
}

/// Relê antes de gravar: se outro programa mexeu no controle, o usuário precisa ver isso primeiro.
fn gravar_guardada(evento: Option<&Path>, lida: &Lida, nova: &Configuracao) -> Result<()> {
    com_canal(evento, |c| {
        let atual = c.ler_configuracao()?;
        ensure!(atual.igual(&lida.configuracao), "a configuração do controle mudou desde a leitura. Confira e grave de novo");
        backup::salvar_configuracao(&backup::pasta()?, &atual).context("sem backup, nada foi gravado")?;
        c.gravar_configuracao(&atual, nova).context("a gravação falhou e pode ter ficado pela metade. O backup de antes está na lista")?;
        Ok(())
    })
}

/// Pedidos de configuração do 8BitDo. Durante a troca a janela mostra que o controle está ocupado.
fn configurar(g: &Gamepad, pedido: &Pedido, guardada: &mut Guardada, foto: &Mutex<Foto>) -> Result<Option<&'static str>> {
    trancar(foto).guardada = Guardada::Ocupada;
    let evento = g.evento();
    let (feito, texto) = match (pedido, &*guardada) {
        (Pedido::GravarConfiguracao(nova), Guardada::Lida(lida)) => {
            (gravar_guardada(evento, lida, nova), Some("Gravado e conferido no controle"))
        }
        (Pedido::Tema(tema), Guardada::Lida(_)) => (com_canal(evento, |c| c.mudar_tema(*tema)), None),
        _ => (Ok(()), None),
    };
    // Mesmo com erro, relê: a janela mostra o que ficou de verdade no controle.
    *guardada = ler_guardada(evento);
    feito.map(|()| texto)
}

/// 8BitDo e Xbox têm leitura e vibração, e o 8BitDo também configuração; os outros pedidos não existem para eles.
/// Com `voltar`, devolve a vez ao DualSense quando ele reaparece no cabo.
fn rodar_gamepad(mut g: Gamepad, voltar: bool, pedidos: &Receiver<Pedido>, foto: &Mutex<Foto>, avisos: &Sender<Aviso>) -> Fim {
    let mut medidas = Medidas::default();
    let mut outros = Vigia { visto: None };
    let mut guardada = Guardada::default();
    let modelo = g.modelo();
    loop {
        // Quatro milissegundos dão as 250 leituras por segundo que as medidas esperam.
        let feito = match pedidos.recv_timeout(Duration::from_millis(4)) {
            Ok(Pedido::Sair) | Err(RecvTimeoutError::Disconnected) => {
                let _ = g.parar();
                return Fim::Fechou;
            }
            Ok(Pedido::Escolher(m)) if m != modelo => {
                let _ = g.parar();
                return Fim::Trocou(m);
            }
            Ok(Pedido::ZerarMedidas) => {
                medidas = Medidas::default();
                Ok(())
            }
            Ok(Pedido::Vibrar { esquerda, direita }) => g.vibrar(esquerda, direita, DURACAO_VIBRACAO),
            Ok(p @ (Pedido::LerConfiguracao | Pedido::GravarConfiguracao(_) | Pedido::Tema(_))) => configurar(&g, &p, &mut guardada, foto)
                .map(|texto| {
                    if let Some(t) = texto {
                        let _ = avisos.send(Aviso::Feito(t.into()));
                    }
                }),
            Ok(_) | Err(RecvTimeoutError::Timeout) => Ok(()),
        };
        if let Err(e) = feito {
            let _ = avisos.send(Aviso::Erro(format!("{e:#}")));
        }
        let Ok(entrada) = g.ler() else {
            let _ = avisos.send(Aviso::Erro("Controle desconectado".into()));
            return Fim::Sumiu;
        };
        let (dualsense, ligados) = outros.ver(|| {
            let d = hid::presenca();
            (d, ligados(d))
        });
        if voltar && dualsense.cabo {
            let _ = g.parar();
            return Fim::Trocou(Modelo::DualSense);
        }
        medidas.somar(&entrada);
        *trancar(foto) = Foto {
            ligacao: Ligacao::Pronto,
            modelo,
            ligados,
            botoes: g.botoes(),
            firmware: g.firmware(),
            // Bateria zerada é relatório curto, que também não traz o movimento.
            sensores: g.completo() && entrada.bateria > 0,
            entrada,
            medidas: medidas.clone(),
            guardada: guardada.clone(),
            ..Foto::default()
        };
    }
}

/// Procura os outros controles uma vez por segundo, não a cada leitura.
struct Vigia<T> {
    visto: Option<(Instant, T)>,
}

impl<T: Copy> Vigia<T> {
    fn ver(&mut self, procurar: impl FnOnce() -> T) -> T {
        match self.visto {
            Some((quando, ha)) if quando.elapsed() < Duration::from_secs(1) => ha,
            _ => {
                let ha = procurar();
                self.visto = Some((Instant::now(), ha));
                ha
            }
        }
    }
}

struct Sessao {
    controle: Dispositivo,
    firmware: Option<u16>,
    vibracao_nova: bool,
    calibrador: Calibrador,
    medidas: Medidas,
    entrada: Entrada,
    backups: Vec<Backup>,
    vibrar: Option<(Instant, Instant, bool, bool)>,
    inicio_da_fase: Instant,
    /// Depois de cada amostra, os dois analógicos precisam sair do centro antes da próxima.
    mexeu: [bool; 2],
}

impl Sessao {
    fn nova(mut controle: Dispositivo, calibrador: Calibrador) -> Self {
        let firmware = controle.versao().ok();
        let backups = backup::pasta().map(|p| backup::listar(&p, &controle.endereco)).unwrap_or_default();
        Self {
            controle,
            firmware,
            vibracao_nova: firmware.is_some_and(|v| v >= 0x0224),
            calibrador,
            medidas: Medidas::default(),
            entrada: Entrada::default(),
            backups,
            vibrar: None,
            inicio_da_fase: Instant::now(),
            mexeu: [false; 2],
        }
    }

    fn rodar(&mut self, pedidos: &Receiver<Pedido>, foto: &Mutex<Foto>, avisos: &Sender<Aviso>) -> Fim {
        let mut buf = [0; 64];
        let mut outros = Vigia { visto: None };
        loop {
            loop {
                match pedidos.try_recv() {
                    Ok(Pedido::Sair) | Err(TryRecvError::Disconnected) => {
                        self.encerrar();
                        return Fim::Fechou;
                    }
                    Ok(Pedido::Escolher(m)) if m != Modelo::DualSense && self.calibrador.fase() == Fase::Livre => {
                        self.encerrar();
                        return Fim::Trocou(m);
                    }
                    Err(TryRecvError::Empty) => break,
                    Ok(p) => {
                        let aviso = match self.executar(&p) {
                            Ok(None) => continue,
                            Ok(Some(texto)) => Aviso::Feito(texto.to_owned()),
                            Err(e) => Aviso::Erro(format!("{e:#}")),
                        };
                        let _ = avisos.send(aviso);
                    }
                }
            }
            let lido = self.controle.ler(Duration::from_millis(20), &mut buf);
            if lido.is_err() {
                let _ = avisos.send(Aviso::Erro("Controle desconectado".into()));
                return Fim::Sumiu;
            }
            if let Err(e) = self.manter_vibracao() {
                self.vibrar = None;
                let _ = avisos.send(Aviso::Erro(format!("{e:#}")));
            }
            if let Ok(Some(n)) = lido
                && let Some(e) = relatorio::ler_entrada(&buf[..n])
            {
                self.entrada = e;
                self.medidas.somar(&e);
                for (m, a) in self.mexeu.iter_mut().zip([&self.medidas.esquerdo, &self.medidas.direito]) {
                    *m |= a.posicao[0].hypot(a.posicao[1]) > 0.7;
                }
            }
            *trancar(foto) = Foto {
                ligacao: Ligacao::Pronto,
                modelo: Modelo::DualSense,
                ligados: outros.ver(|| ligados(hid::presenca())),
                botoes: &relatorio::BOTOES,
                sensores: true,
                firmware: self.firmware,
                entrada: self.entrada,
                medidas: self.medidas.clone(),
                fase: self.calibrador.fase(),
                pode_avancar: self.pode_avancar(),
                pendente: self.calibrador.pendente(),
                guardada: Guardada::NaoLida,
                backups: self.backups.clone(),
            };
        }
    }

    fn pode_avancar(&self) -> bool {
        let m = &self.medidas;
        match self.calibrador.fase() {
            Fase::Livre => false,
            Fase::Centro { .. } => self.mexeu == [true; 2] && m.esquerdo.parado && m.direito.parado,
            Fase::Alcance => {
                let voltas = m.esquerdo.voltas.min(m.direito.voltas);
                let passou_por_tudo = [&m.esquerdo, &m.direito].iter().all(|a| a.menor_alcance().is_some());
                voltas >= VOLTAS_DO_ALCANCE || (passou_por_tudo && self.inicio_da_fase.elapsed() >= ESPERA_DO_ALCANCE)
            }
        }
    }

    fn executar(&mut self, pedido: &Pedido) -> Result<Option<&'static str>> {
        let calibrando = self.calibrador.fase() != Fase::Livre;
        ensure!(!calibrando || matches!(pedido, Pedido::Avancar | Pedido::Desfazer), "termine ou cancele a calibração em andamento");
        match *pedido {
            Pedido::ZerarMedidas => self.medidas = Medidas::default(),
            Pedido::Vibrar { esquerda, direita } => {
                let agora = Instant::now();
                self.vibrar = Some((agora + DURACAO_VIBRACAO, agora, esquerda, direita));
            }
            Pedido::Resistencia(g, duro) => self.controle.escrever(&relatorio::resistencia(g, duro))?,
            Pedido::Luz(r, g, b) => self.controle.escrever(&relatorio::luz(r, g, b))?,
            Pedido::PrepararAudio => self.controle.escrever(&relatorio::audio(self.entrada.fone))?,
            Pedido::Iniciar(fase) => {
                // Motor ligado treme o analógico e estraga a amostra.
                self.vibrar = None;
                self.controle.escrever(&relatorio::vibrar(0, 0, self.vibracao_nova))?;
                let (pasta, endereco) = (backup::pasta()?, self.controle.endereco.clone());
                let r = self.calibrador.iniciar(&mut self.controle, fase, |a| backup::salvar(&pasta, &endereco, a));
                self.backups = backup::listar(&pasta, &endereco);
                r?;
                self.recomecar();
            }
            Pedido::Avancar => {
                ensure!(self.pode_avancar(), "siga a instrução antes de continuar");
                if matches!(self.calibrador.fase(), Fase::Centro { .. }) {
                    self.calibrador.amostrar(&mut self.controle)?;
                    self.mexeu = [false; 2];
                }
                if matches!(self.calibrador.fase(), Fase::Alcance | Fase::Centro { amostras: super::calibracao::AMOSTRAS_DO_CENTRO }) {
                    self.calibrador.concluir(&mut self.controle)?;
                    self.recomecar();
                    return Ok(Some("Calibração aplicada. Confira antes de gravar."));
                }
            }
            Pedido::Desfazer => {
                let desfeito = self.calibrador.desfazer(&mut self.controle)?;
                self.recomecar();
                return Ok(Some(match desfeito {
                    Desfeito::Tudo => "Ajuste anterior restaurado",
                    Desfeito::FaltaGravar => "Ajuste anterior aplicado. Clique em Gravar para garantir que ele fique no controle.",
                }));
            }
            Pedido::Gravar => {
                self.calibrador.gravar(&mut self.controle)?;
                return Ok(Some("Calibração gravada no controle"));
            }
            Pedido::Restaurar(ajuste) => {
                let (pasta, endereco) = (backup::pasta()?, self.controle.endereco.clone());
                let r = self.calibrador.restaurar(&mut self.controle, &ajuste, |a| backup::salvar(&pasta, &endereco, a));
                self.backups = backup::listar(&pasta, &endereco);
                r?;
                self.recomecar();
                return Ok(Some("Backup aplicado. Confira antes de gravar."));
            }
            Pedido::Escolher(_) | Pedido::Sair | Pedido::LerConfiguracao | Pedido::GravarConfiguracao(_) | Pedido::Tema(_) => {}
        }
        Ok(None)
    }

    fn recomecar(&mut self) {
        self.medidas = Medidas::default();
        self.mexeu = [false; 2];
        self.inicio_da_fase = Instant::now();
    }

    fn manter_vibracao(&mut self) -> Result<()> {
        let Some((fim, proximo, esquerda, direita)) = self.vibrar else { return Ok(()) };
        let agora = Instant::now();
        if agora >= fim {
            self.vibrar = None;
            return self.controle.escrever(&relatorio::vibrar(0, 0, self.vibracao_nova));
        }
        if agora >= proximo {
            let forca = |liga: bool| if liga { 255 } else { 0 };
            self.controle.escrever(&relatorio::vibrar(forca(esquerda), forca(direita), self.vibracao_nova))?;
            // O controle para sozinho se o comando não se repete.
            self.vibrar = Some((fim, agora + Duration::from_millis(300), esquerda, direita));
        }
        Ok(())
    }

    fn encerrar(&mut self) {
        if self.calibrador.fase() != Fase::Livre {
            let _ = self.calibrador.desfazer(&mut self.controle);
        }
        for saida in [
            relatorio::vibrar(0, 0, self.vibracao_nova),
            relatorio::resistencia(Gatilho::L2, false),
            relatorio::resistencia(Gatilho::R2, false),
        ] {
            let _ = self.controle.escrever(&saida);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escolha_do_usuario_vence_e_sem_ela_vence_o_que_da_para_usar() {
        let [nada, cabo, bluetooth] = [(false, false), (true, false), (false, true)].map(|(cabo, bluetooth)| Presenca { cabo, bluetooth });
        let (oito, xbox) = (Some(Modelo::OitoBitDo), Some(Modelo::Xbox));
        for (escolhido, dualsense, gamepads, quer) in [
            (None, nada, [true, false], oito),
            (None, cabo, [true, true], None),
            (None, bluetooth, [false, true], xbox),
            (None, nada, [false, false], None),
            (oito, cabo, [true, true], oito),
            (xbox, cabo, [true, true], xbox),
            (xbox, cabo, [true, false], None),
            (xbox, nada, [true, false], oito),
            (Some(Modelo::DualSense), cabo, [true, true], None),
            (Some(Modelo::DualSense), bluetooth, [true, true], None),
            (Some(Modelo::DualSense), nada, [true, false], oito),
        ] {
            let ligados = [dualsense.alguma(), gamepads[0], gamepads[1]];
            assert_eq!(gamepad_da_vez(escolhido, dualsense, ligados), quer, "{escolhido:?} {ligados:?}");
        }
    }
}
