//! Calibração dos analógicos pelos comandos de fábrica (0x80 a 0x83).
//!
//! Protocolo levantado pelo DualShock Calibration GUI (MIT, <https://github.com/dualshock-tools/dualshock-tools.github.io>).
//! Centro e alcance mudam só a memória volátil; `gravar` é o único passo que sobrevive a desligar o controle.
use anyhow::{Context, Result, bail, ensure};
use std::time::Duration;

/// Os 12 valores de ajuste: quatro limites por analógico e os dois centros.
pub type Ajuste = [u16; 12];
pub const AMOSTRAS_DO_CENTRO: u8 = 4;

/// Troca de relatórios de recurso com o controle.
pub trait Canal {
    fn enviar(&mut self, id: u8, dados: &[u8]) -> Result<()>;
    fn receber(&mut self, id: u8) -> Result<[u8; 64]>;
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Fase {
    #[default]
    Livre,
    Centro {
        amostras: u8,
    },
    Alcance,
}

#[derive(Debug, Default)]
pub struct Calibrador {
    fase: Fase,
    /// Ajuste de antes da primeira mudança ainda não gravada.
    anterior: Option<Ajuste>,
    /// Uma restauração não foi confirmada: o que está no controle não pode ser gravado.
    incerto: bool,
    /// Uma gravação começou e não foi confirmada: a memória permanente pode ter qualquer dos dois ajustes.
    gravacao_incerta: bool,
}

const TESTE: u8 = 0x80;
const RESPOSTA_TESTE: u8 = 0x81;
const CALIBRAR: u8 = 0x82;
const RESPOSTA_CALIBRAR: u8 = 0x83;
const TRAVADO: [u8; 4] = [3, 3, 2, 1];
const DESTRAVADO: [u8; 4] = [3, 3, 2, 0];

pub fn ler_ajuste(canal: &mut impl Canal) -> Result<Ajuste> {
    canal.enviar(TESTE, &[12, 2])?;
    for _ in 0..5 {
        std::thread::sleep(Duration::from_millis(100));
        let r = canal.receber(RESPOSTA_TESTE)?;
        if r[0] == RESPOSTA_TESTE && r[1] == 12 && matches!(r[2], 2 | 4) && r[3] == 2 {
            return Ok(std::array::from_fn(|i| u16::from_le_bytes([r[4 + 2 * i], r[5 + 2 * i]])));
        }
    }
    bail!("o controle não informou a calibração atual; pode não ser original")
}

fn escrever_ajuste(canal: &mut impl Canal, ajuste: &Ajuste) -> Result<()> {
    let mut dados = vec![12, 1];
    dados.extend(ajuste.iter().flat_map(|v| v.to_le_bytes()));
    canal.enviar(TESTE, &dados)?;
    ensure!(ler_ajuste(canal)? == *ajuste, "o controle não aceitou os valores restaurados");
    Ok(())
}

fn calibrar(canal: &mut impl Canal, comando: [u8; 3], quer: [u8; 3]) -> Result<()> {
    canal.enviar(CALIBRAR, &comando)?;
    let r = canal.receber(RESPOSTA_CALIBRAR)?;
    ensure!(r[0] == RESPOSTA_CALIBRAR && r[1..4] == quer, "o controle recusou a calibração (resposta {:02x?})", &r[..4]);
    Ok(())
}

fn estado_da_memoria(canal: &mut impl Canal) -> Result<[u8; 4]> {
    canal.enviar(TESTE, &[3, 3])?;
    let mut r = [0; 64];
    for _ in 0..5 {
        r = canal.receber(RESPOSTA_TESTE)?;
        if r[0] == RESPOSTA_TESTE && r[1..4] == TRAVADO[..3] {
            return Ok([r[1], r[2], r[3], r[4]]);
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    bail!("não consegui confirmar a trava da memória ({:02x?}); desligue e ligue o controle", &r[1..5])
}

fn travar(canal: &mut impl Canal) -> Result<()> {
    canal.enviar(TESTE, &[3, 1])?;
    canal.receber(RESPOSTA_TESTE)?;
    Ok(())
}

/// Com a memória aberta, uma calibração temporária poderia virar permanente.
fn garantir_trava(canal: &mut impl Canal) -> Result<()> {
    if estado_da_memoria(canal)? != TRAVADO {
        travar(canal)?;
        ensure!(estado_da_memoria(canal)? == TRAVADO, "a memória do controle não travou; desligue e ligue o controle");
    }
    Ok(())
}

/// O que `desfazer` conseguiu garantir.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Desfeito {
    Tudo,
    /// Uma gravação falhou antes: só gravar de novo garante o ajuste anterior na memória permanente.
    FaltaGravar,
}

impl Calibrador {
    pub fn fase(&self) -> Fase {
        self.fase
    }

    pub fn pendente(&self) -> bool {
        self.anterior.is_some() && self.fase == Fase::Livre
    }

    /// Começa uma calibração. `guardar` recebe o ajuste atual e precisa salvar o backup antes de qualquer mudança.
    pub fn iniciar(&mut self, canal: &mut impl Canal, fase: Fase, guardar: impl FnOnce(&Ajuste) -> Result<()>) -> Result<()> {
        self.exigir(Fase::Livre)?;
        let (alvo, fase) = match fase {
            Fase::Livre => bail!("escolha centro ou alcance"),
            Fase::Centro { .. } => (1, Fase::Centro { amostras: 0 }),
            Fase::Alcance => (2, Fase::Alcance),
        };
        ensure!(!self.incerto, "a última restauração não foi confirmada; use Desfazer ou desligue e ligue o controle");
        let atual = ler_ajuste(canal)?;
        guardar(&atual).context("o backup falhou, então nada foi alterado")?;
        garantir_trava(canal)?;
        self.anterior.get_or_insert(atual);
        self.fase = fase;
        if let Err(e) = calibrar(canal, [1, 1, alvo], [1, alvo, 1]) {
            return Err(self.abortar(canal, e));
        }
        Ok(())
    }

    pub fn amostrar(&mut self, canal: &mut impl Canal) -> Result<()> {
        let Fase::Centro { amostras } = self.fase else { bail!("a calibração do centro não está em andamento") };
        ensure!(amostras < AMOSTRAS_DO_CENTRO, "todas as amostras já foram colhidas");
        if let Err(e) = calibrar(canal, [3, 1, 1], [1, 1, 1]) {
            return Err(self.abortar(canal, e));
        }
        self.fase = Fase::Centro { amostras: amostras + 1 };
        Ok(())
    }

    pub fn concluir(&mut self, canal: &mut impl Canal) -> Result<()> {
        let alvo = match self.fase {
            Fase::Centro { amostras: AMOSTRAS_DO_CENTRO } => 1,
            Fase::Centro { .. } => bail!("faltam amostras do centro"),
            Fase::Alcance => 2,
            Fase::Livre => bail!("nenhuma calibração em andamento"),
        };
        if let Err(e) = calibrar(canal, [2, 1, alvo], [1, alvo, 2]) {
            return Err(self.abortar(canal, e));
        }
        self.fase = Fase::Livre;
        Ok(())
    }

    /// Sai da calibração em andamento e volta ao ajuste anterior às mudanças não gravadas.
    pub fn desfazer(&mut self, canal: &mut impl Canal) -> Result<Desfeito> {
        let Some(anterior) = self.anterior else { bail!("não há mudança para desfazer") };
        let alvo = match self.fase {
            Fase::Livre => None,
            Fase::Centro { .. } => Some(1),
            Fase::Alcance => Some(2),
        };
        if let Some(alvo) = alvo {
            // Encerrar cedo pode responder erro; o que vale é a restauração conferida abaixo.
            let _ = calibrar(canal, [2, 1, alvo], [1, alvo, 2]);
            self.fase = Fase::Livre;
        }
        self.escrever(canal, &anterior)?;
        if self.gravacao_incerta {
            garantir_trava(canal)?;
            return Ok(Desfeito::FaltaGravar);
        }
        self.anterior = None;
        Ok(Desfeito::Tudo)
    }

    /// Retoma depois de o controle sumir e voltar: ele pode ter mantido a mudança ou, se desligou, perdido.
    pub fn reconectar(&mut self, canal: &mut impl Canal) -> Result<()> {
        let Some(anterior) = self.anterior else { return Ok(()) };
        if self.fase != Fase::Livre {
            self.desfazer(canal)?;
        } else if ler_ajuste(canal)? == anterior && !self.gravacao_incerta {
            (self.anterior, self.incerto) = (None, false);
        }
        Ok(())
    }

    fn escrever(&mut self, canal: &mut impl Canal, ajuste: &Ajuste) -> Result<()> {
        self.incerto = true;
        escrever_ajuste(canal, ajuste)?;
        self.incerto = false;
        Ok(())
    }

    /// Aplica um backup de forma temporária, como uma calibração nova.
    pub fn restaurar(&mut self, canal: &mut impl Canal, ajuste: &Ajuste, guardar: impl FnOnce(&Ajuste) -> Result<()>) -> Result<()> {
        self.exigir(Fase::Livre)?;
        let atual = ler_ajuste(canal)?;
        guardar(&atual).context("o backup falhou, então nada foi alterado")?;
        garantir_trava(canal)?;
        self.anterior.get_or_insert(atual);
        self.escrever(canal, ajuste)
    }

    /// Grava na memória permanente do controle.
    pub fn gravar(&mut self, canal: &mut impl Canal) -> Result<()> {
        self.exigir(Fase::Livre)?;
        ensure!(self.anterior.is_some(), "não há calibração nova para gravar");
        ensure!(!self.incerto, "a última restauração não foi confirmada; use Desfazer ou desligue e ligue o controle");
        self.gravacao_incerta = true;
        let abriu = Self::destravar(canal);
        // Trava mesmo se algo falhou: a memória não pode ficar aberta. É travar que grava.
        travar(canal).and_then(|()| garantir_trava(canal)).context("a gravação não foi confirmada; tente gravar de novo")?;
        abriu.context("a gravação não foi confirmada; tente gravar de novo")?;
        (self.gravacao_incerta, self.anterior) = (false, None);
        Ok(())
    }

    fn destravar(canal: &mut impl Canal) -> Result<()> {
        canal.enviar(TESTE, &[3, 2, 101, 50, 64, 12])?;
        canal.receber(RESPOSTA_TESTE)?;
        ensure!(estado_da_memoria(canal)? == DESTRAVADO, "o controle não abriu a memória para gravar");
        Ok(())
    }

    fn exigir(&self, fase: Fase) -> Result<()> {
        ensure!(self.fase == fase, "termine ou cancele a calibração em andamento");
        Ok(())
    }

    fn abortar(&mut self, canal: &mut impl Canal, causa: anyhow::Error) -> anyhow::Error {
        match self.desfazer(canal) {
            Ok(_) => causa.context("a calibração falhou e o ajuste de antes das mudanças não gravadas foi restaurado"),
            Err(e) => causa.context(format!("a calibração falhou e não consegui restaurar ({e:#}); desligue e ligue o controle")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ORIGINAL: Ajuste = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 1200];

    /// Controle de mentira: memória volátil, memória permanente e a trava.
    #[expect(clippy::struct_excessive_bools, reason = "cada bool liga uma falha independente")]
    struct Falso {
        ram: Ajuste,
        permanente: Ajuste,
        travado: bool,
        recusa: Option<[u8; 3]>,
        ignora_escrita: bool,
        ignora_destrava: bool,
        estado_ilegivel: bool,
        /// O comando de travar chega e grava, mas a resposta se perde.
        falha_ao_travar: bool,
        falhar: bool,
        resposta: [u8; 64],
        enviados: Vec<(u8, Vec<u8>)>,
    }

    impl Falso {
        fn novo() -> Self {
            Self {
                ram: ORIGINAL,
                permanente: ORIGINAL,
                travado: true,
                recusa: None,
                ignora_escrita: false,
                ignora_destrava: false,
                estado_ilegivel: false,
                falha_ao_travar: false,
                falhar: false,
                resposta: [0; 64],
                enviados: vec![],
            }
        }
        fn mexeu(&self) -> bool {
            self.enviados.iter().any(|(id, d)| *id == CALIBRAR || d[..2] == [12, 1])
        }
    }

    impl Canal for Falso {
        fn enviar(&mut self, id: u8, d: &[u8]) -> Result<()> {
            self.enviados.push((id, d.to_vec()));
            self.resposta = [0; 64];
            self.resposta[0] = id + 1;
            match (id, d) {
                (TESTE, [12, 2]) => {
                    self.resposta[1..4].copy_from_slice(&[12, 2, 2]);
                    for (i, v) in self.ram.iter().enumerate() {
                        self.resposta[4 + 2 * i..6 + 2 * i].copy_from_slice(&v.to_le_bytes());
                    }
                }
                (TESTE, [12, 1, ..]) if self.ignora_escrita => {}
                (TESTE, [12, 1, v @ ..]) => self.ram = std::array::from_fn(|i| u16::from_le_bytes([v[2 * i], v[2 * i + 1]])),
                (TESTE, [3, 2, 101, 50, 64, 12]) => self.travado = self.ignora_destrava,
                (TESTE, [3, 1]) => {
                    if !self.travado {
                        self.permanente = self.ram;
                    }
                    self.travado = true;
                    self.falhar = self.falha_ao_travar;
                }
                (TESTE, [3, 3]) if self.estado_ilegivel => {}
                (TESTE, [3, 3]) => self.resposta[1..5].copy_from_slice(&[3, 3, 2, u8::from(self.travado)]),
                (CALIBRAR, [passo, 1, alvo]) => {
                    if self.recusa == Some([*passo, 1, *alvo]) {
                        self.resposta[1..4].copy_from_slice(&[1, *alvo, 9]);
                    } else {
                        self.resposta[1..4].copy_from_slice(&[1, *alvo, if *passo == 2 { 2 } else { 1 }]);
                        if *passo == 2 {
                            self.ram[usize::from(*alvo)] += 100;
                        }
                    }
                }
                outro => panic!("comando inesperado: {outro:?}"),
            }
            Ok(())
        }
        fn receber(&mut self, _: u8) -> Result<[u8; 64]> {
            ensure!(!std::mem::take(&mut self.falhar), "tempo esgotado");
            Ok(self.resposta)
        }
    }

    const CENTRO: Fase = Fase::Centro { amostras: 0 };

    fn centro_completo(sut: &mut Calibrador, c: &mut Falso) {
        sut.iniciar(c, CENTRO, |_| Ok(())).unwrap();
        for _ in 0..AMOSTRAS_DO_CENTRO {
            sut.amostrar(c).unwrap();
        }
        sut.concluir(c).unwrap();
    }

    #[test]
    fn centro_e_temporario_ate_gravar() {
        let (mut sut, mut c) = (Calibrador::default(), Falso::novo());
        centro_completo(&mut sut, &mut c);
        assert!(sut.pendente());
        assert_ne!(c.ram, ORIGINAL);
        assert_eq!(c.permanente, ORIGINAL);
        sut.gravar(&mut c).unwrap();
        assert_eq!(c.permanente, c.ram);
        assert!(c.travado && !sut.pendente());
    }

    #[test]
    fn sem_backup_nada_muda() {
        let (mut sut, mut c) = (Calibrador::default(), Falso::novo());
        assert!(sut.iniciar(&mut c, Fase::Alcance, |_| bail!("disco cheio")).is_err());
        assert!(!c.mexeu());
        assert_eq!((sut.fase(), sut.pendente()), (Fase::Livre, false));
    }

    #[test]
    fn desfazer_volta_ao_ajuste_de_antes_das_duas_calibracoes() {
        let (mut sut, mut c) = (Calibrador::default(), Falso::novo());
        centro_completo(&mut sut, &mut c);
        sut.iniciar(&mut c, Fase::Alcance, |_| Ok(())).unwrap();
        sut.concluir(&mut c).unwrap();
        sut.desfazer(&mut c).unwrap();
        assert_eq!(c.ram, ORIGINAL);
        assert!(!sut.pendente());
    }

    #[test]
    fn cancelar_no_meio_ou_recusa_do_controle_restaura() {
        let (mut sut, mut c) = (Calibrador::default(), Falso::novo());
        sut.iniciar(&mut c, Fase::Alcance, |_| Ok(())).unwrap();
        sut.desfazer(&mut c).unwrap();
        assert_eq!((c.ram, sut.fase()), (ORIGINAL, Fase::Livre));

        sut.iniciar(&mut c, CENTRO, |_| Ok(())).unwrap();
        c.recusa = Some([3, 1, 1]);
        assert!(sut.amostrar(&mut c).is_err());
        assert_eq!((c.ram, sut.fase(), sut.pendente()), (ORIGINAL, Fase::Livre, false));
    }

    #[test]
    fn nao_conclui_o_centro_sem_as_quatro_amostras_nem_grava_no_meio() {
        let (mut sut, mut c) = (Calibrador::default(), Falso::novo());
        sut.iniciar(&mut c, CENTRO, |_| Ok(())).unwrap();
        sut.amostrar(&mut c).unwrap();
        assert!(sut.concluir(&mut c).is_err());
        assert!(sut.gravar(&mut c).is_err());
        assert_eq!(c.permanente, ORIGINAL);
    }

    #[test]
    fn restauracao_sem_confirmacao_impede_gravar_ate_dar_certo() {
        let (mut sut, mut c) = (Calibrador::default(), Falso::novo());
        centro_completo(&mut sut, &mut c);
        c.ignora_escrita = true;
        assert!(sut.desfazer(&mut c).is_err());
        assert!(sut.gravar(&mut c).is_err());
        assert_eq!(c.permanente, ORIGINAL);
        c.ignora_escrita = false;
        sut.desfazer(&mut c).unwrap();
        assert_eq!(c.ram, ORIGINAL);
    }

    #[test]
    fn restaurar_guarda_o_atual_e_continua_temporario() {
        let (mut sut, mut c) = (Calibrador::default(), Falso::novo());
        assert!(sut.restaurar(&mut c, &[7; 12], |_| bail!("disco cheio")).is_err());
        assert!(!c.mexeu());
        let mut guardado = None;
        sut.restaurar(&mut c, &[7; 12], |a| {
            guardado = Some(*a);
            Ok(())
        })
        .unwrap();
        assert_eq!((guardado, c.ram, c.permanente), (Some(ORIGINAL), [7; 12], ORIGINAL));
    }

    #[test]
    fn gravacao_sem_resposta_nao_finge_que_desfez() {
        let (mut sut, mut c) = (Calibrador::default(), Falso::novo());
        centro_completo(&mut sut, &mut c);
        c.falha_ao_travar = true;
        assert!(sut.gravar(&mut c).is_err());
        assert_ne!(c.permanente, ORIGINAL, "o controle gravou apesar do erro");
        c.falha_ao_travar = false;
        assert_eq!(sut.desfazer(&mut c).unwrap(), Desfeito::FaltaGravar);
        assert!(sut.pendente());
        sut.gravar(&mut c).unwrap();
        assert_eq!((c.permanente, sut.pendente()), (ORIGINAL, false));
    }

    #[test]
    fn controle_que_nao_abre_a_memoria_nao_vira_sucesso() {
        let (mut sut, mut c) = (Calibrador::default(), Falso::novo());
        centro_completo(&mut sut, &mut c);
        c.ignora_destrava = true;
        assert!(sut.gravar(&mut c).is_err());
        assert!(sut.pendente() && c.travado);
        assert_eq!(c.permanente, ORIGINAL);
    }

    #[test]
    fn estado_ilegivel_da_memoria_impede_calibrar() {
        let (mut sut, mut c) = (Calibrador::default(), Falso::novo());
        (c.travado, c.estado_ilegivel) = (false, true);
        assert!(sut.iniciar(&mut c, CENTRO, |_| Ok(())).is_err());
        assert!(!c.mexeu());
    }

    #[test]
    fn reconectar_mantem_a_pendencia_so_se_o_controle_manteve_a_mudanca() {
        let (mut sut, mut c) = (Calibrador::default(), Falso::novo());
        centro_completo(&mut sut, &mut c);
        sut.reconectar(&mut c).unwrap();
        assert!(sut.pendente());
        c.ram = c.permanente; // desligou e ligou
        sut.reconectar(&mut c).unwrap();
        assert!(!sut.pendente());

        sut.iniciar(&mut c, Fase::Alcance, |_| Ok(())).unwrap();
        c.ram = [9; 12]; // caiu no meio
        sut.reconectar(&mut c).unwrap();
        assert_eq!((c.ram, sut.fase(), sut.pendente()), (ORIGINAL, Fase::Livre, false));
    }

    #[test]
    fn memoria_encontrada_aberta_e_travada_antes_de_calibrar() {
        let (mut sut, mut c) = (Calibrador::default(), Falso::novo());
        c.travado = false;
        centro_completo(&mut sut, &mut c);
        assert_eq!((c.travado, c.permanente), (true, ORIGINAL));
    }
}
