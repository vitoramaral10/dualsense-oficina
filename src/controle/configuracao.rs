//! Configuração guardada no 8BitDo Ultimate 2: um registro de 1592 bytes com três perfis, mais os passos das macros.
//! Formato documentado por Miguel Sanz em 8bitdo-ultimate2-linux (MIT; aviso em `LICENCAS.md`).
use anyhow::{Context, Result, ensure};
use std::collections::BTreeMap;

pub const TAMANHO: usize = 1592;
pub const PERFIS: usize = 3;
pub const MACROS: usize = 4;
pub const LUZES: usize = 24;
/// O aplicativo oficial nunca grava mais que isto.
pub const MAX_PASSOS: usize = 200;
/// Repete até o botão ser apertado de novo.
pub const SEM_FIM: u32 = u32::MAX;
/// Espaço de cada macro na memória do controle.
pub const AREA_DA_MACRO: u32 = 4096;
/// Modo do controle no X-input, o único em que a configuração foi conferida.
const MODO_XINPUT: u16 = 3;

const LIGADO: u32 = 0x2020_0911;
const DESLIGADO: u32 = 0x2019_0000;
const CRC: usize = 12;
const MODO: usize = 16;
const PERFIL_ATIVO: usize = 18;
const TAMANHO_DO_NOME: usize = 32;
const TAMANHO_DO_PASSO: usize = 10;

/// Botões físicos, na ordem do registro.
pub const FISICOS: [&str; 22] = [
    "A",
    "B",
    "X",
    "Y",
    "LB",
    "RB",
    "LT",
    "RT",
    "L3",
    "R3",
    "Menos (−)",
    "Mais (+)",
    "Estrela",
    "Home",
    "Cima",
    "Baixo",
    "Esquerda",
    "Direita",
    "PR",
    "PL",
    "L4",
    "R4",
];
/// Posição do primeiro botão extra em [`FISICOS`].
pub const PRIMEIRO_EXTRA: usize = 18;

/// O que um botão pode fazer. As 16 primeiras se combinam; as 21 primeiras, mais PR a R4, disparam macro.
pub const FUNCOES: [(u32, &str); 35] = [
    (0x2000, "A"),
    (0x1000, "B"),
    (0x10, "X"),
    (0x20, "Y"),
    (0x400, "LB"),
    (0x800, "RB"),
    (0x4000, "LT"),
    (0x8000, "RT"),
    (0x2, "L3"),
    (0x4, "R3"),
    (0x8, "Menos (−)"),
    (0x1, "Mais (+)"),
    (0x200, "Cima"),
    (0x100, "Baixo"),
    (0x80, "Esquerda"),
    (0x40, "Direita"),
    (0x200_0000, "PR"),
    (0x400_0000, "PL"),
    (0x20_0000, "L4"),
    (0x4000_0000, "R4"),
    (0x1_0000, "Menu"),
    (0x2_0000, "Home"),
    (0x40_0000, "Captura de tela"),
    (0x10_0000, "P5"),
    (0x80_0000, "Turbo"),
    (0x100_0000, "Turbo automático"),
    (0x0800_0010, "Analógico esquerdo: cima"),
    (0x0800_0020, "Analógico esquerdo: baixo"),
    (0x0800_0040, "Analógico esquerdo: esquerda"),
    (0x0800_0080, "Analógico esquerdo: direita"),
    (0x0800_0001, "Analógico direito: cima"),
    (0x0800_0002, "Analógico direito: baixo"),
    (0x0800_0004, "Analógico direito: esquerda"),
    (0x0800_0008, "Analógico direito: direita"),
    (0, "Nenhuma"),
];
pub const COMBINAVEIS: usize = 16;
pub const GATILHOS_DE_MACRO: usize = 21;

/// Nome da função, ou das várias funções apertadas juntas.
pub fn nome_da_funcao(codigo: u32) -> String {
    if let Some((_, nome)) = FUNCOES.iter().find(|(c, _)| *c == codigo) {
        return (*nome).to_owned();
    }
    let juntas: Vec<_> = FUNCOES[..COMBINAVEIS].iter().filter(|(c, _)| codigo & c != 0).collect();
    if juntas.iter().map(|(c, _)| c).sum::<u32>() == codigo {
        return juntas.iter().map(|(_, n)| *n).collect::<Vec<_>>().join(" + ");
    }
    format!("Outra (0x{codigo:x})")
}

/// Um ajuste do perfil: onde fica no perfil 1, a distância até o perfil seguinte e como se lê.
#[derive(Debug, Clone, Copy)]
pub struct Campo {
    base: usize,
    passo: usize,
    tipo: Tipo,
}

#[derive(Debug, Clone, Copy)]
enum Tipo {
    Byte,
    Palavra,
    Bit(u32),
    /// Fração em ponto flutuante, vista em quintos como no aplicativo oficial.
    Quinto,
    /// 0 desligado, 1 analógico direito, 2 analógico esquerdo; o desligado mora no marcador da seção.
    Giro,
}

const fn byte(base: usize, passo: usize) -> Campo {
    Campo { base, passo, tipo: Tipo::Byte }
}
const fn palavra(base: usize, passo: usize) -> Campo {
    Campo { base, passo, tipo: Tipo::Palavra }
}
const fn opcao(bit: u32) -> Campo {
    Campo { base: 204, passo: 8, tipo: Tipo::Bit(bit) }
}

pub const MOTORES: [Campo; 2] = [Campo { base: 120, passo: 12, tipo: Tipo::Quinto }, Campo { base: 124, passo: 12, tipo: Tipo::Quinto }];
/// Início e fim do curso, esquerdo e direito.
pub const ANALOGICOS: [[Campo; 2]; 2] = [[byte(156, 8), byte(157, 8)], [byte(158, 8), byte(159, 8)]];
pub const GATILHOS: [[Campo; 2]; 2] = [[byte(180, 8), byte(181, 8)], [byte(182, 8), byte(183, 8)]];
pub const VIBRACAO_DOS_GATILHOS: [[Campo; 2]; 2] = [[byte(1152, 8), byte(1153, 8)], [byte(1154, 8), byte(1155, 8)]];
/// Inverter X e Y do esquerdo e X e Y do direito.
pub const INVERTER: [Campo; 4] = [opcao(1), opcao(2), opcao(4), opcao(8)];
pub const TROCAR_ANALOGICOS: Campo = opcao(0x10);
pub const TROCAR_GATILHOS: Campo = opcao(0x80);
pub const TROCAR_DIRECIONAL: Campo = opcao(0x100);
pub const GATILHOS_VIBRAM: Campo = opcao(0x8000);
pub const GIRO: Campo = Campo { base: 1183, passo: 12, tipo: Tipo::Giro };
pub const GIRO_BOTAO: Campo = palavra(1176, 12);
pub const GIRO_ACIONAMENTO: Campo = byte(1180, 12);
pub const GIRO_SENSIBILIDADE: Campo = byte(1181, 12);
pub const GIRO_COMPENSACAO: Campo = byte(1182, 12);
pub const COR_DINAMICA: [Campo; 2] = [palavra(1212, 12), palavra(1216, 12)];
pub const COR_DA_RODA: [Campo; 2] = [palavra(1248, 16), palavra(1252, 16)];
pub const VELOCIDADE_DA_RODA: Campo = byte(1256, 16);

pub const fn funcao(botao: usize) -> Campo {
    palavra(228 + 4 * botao, 92)
}
pub const fn cor_da_luz(luz: usize) -> Campo {
    palavra(1296 + 4 * luz, 100)
}

/// Marcador de cada seção do perfil: (base, passo). O do giro fica de fora: ali, desligado é uma escolha.
const SECOES: [(usize, usize); 10] =
    [(116, 12), (152, 8), (176, 8), (1148, 8), (200, 8), (224, 92), (1208, 12), (1244, 16), (1292, 100), (500, 216)];
const SECAO_DO_GIRO: (usize, usize) = (1172, 12);
const SECAO_DAS_MACROS: (usize, usize) = (500, 216);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Passo {
    pub ms: u16,
    /// Os 16 bits de baixo dos códigos em [`FUNCOES`].
    pub botoes: u16,
    /// X e Y de cada analógico: 127 é o centro, 0 é esquerda ou cima.
    pub esquerdo: [u8; 2],
    pub direito: [u8; 2],
}

/// Cabeçalho de uma macro; os passos ficam em [`Configuracao::macros`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Macro {
    pub botao: u32,
    pub vezes: u32,
    pub intervalo: u32,
}

/// (perfil, posição) de uma macro.
pub type Lugar = (usize, usize);

/// Tudo que o controle guarda e o programa altera. Os bytes que ninguém edita ficam como vieram.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Configuracao {
    registro: Vec<u8>,
    /// Passos, no formato do controle, das macros que o registro declara.
    macros: BTreeMap<Lugar, Vec<u8>>,
}

impl Configuracao {
    /// Os passos das macros vêm depois, com [`Self::guardar_passos`].
    pub fn nova(registro: Vec<u8>) -> Result<Self> {
        ensure!(registro.len() == TAMANHO, "configuração com {} bytes, esperava {TAMANHO}", registro.len());
        let c = Self { registro, macros: BTreeMap::new() };
        let modo = u16::from_le_bytes([c.registro[MODO], c.registro[MODO + 1]]);
        ensure!(modo == MODO_XINPUT, "o controle está no modo {modo}; ligue-o só com o Home");
        Ok(c)
    }

    pub fn registro(&self) -> &[u8] {
        &self.registro
    }

    pub fn macros(&self) -> &BTreeMap<Lugar, Vec<u8>> {
        &self.macros
    }

    fn palavra(&self, em: usize) -> u32 {
        let mut b = [0; 4];
        b.copy_from_slice(&self.registro[em..em + 4]);
        u32::from_le_bytes(b)
    }

    fn por(&mut self, em: usize, bytes: &[u8]) {
        self.registro[em..em + bytes.len()].copy_from_slice(bytes);
    }

    /// Perfil em uso, ou `None` no padrão de fábrica.
    pub fn ativo(&self) -> Option<usize> {
        Some(usize::from(self.registro[PERFIL_ATIVO])).filter(|p| *p < PERFIS)
    }

    /// O botão de perfil muda isto a qualquer hora; não é edição do usuário.
    pub fn copiar_ativo(&mut self, de: &Self) {
        self.registro[PERFIL_ATIVO..PERFIL_ATIVO + 2].copy_from_slice(&de.registro[PERFIL_ATIVO..PERFIL_ATIVO + 2]);
    }

    /// Mesma configuração, sem contar o perfil em uso nem a soma de verificação.
    pub fn igual(&self, outra: &Self) -> bool {
        self.macros == outra.macros && diferenca(&self.registro, &outra.registro).is_none()
    }

    pub fn ligado(&self, perfil: usize) -> bool {
        self.palavra(4 * perfil) == LIGADO
    }

    /// Zero é como o aplicativo oficial apaga um perfil: os valores ficam, sem uso.
    pub fn desligar(&mut self, perfil: usize) {
        self.por(4 * perfil, &0_u32.to_le_bytes());
    }

    pub fn nome(&self, perfil: usize) -> String {
        let em = 20 + TAMANHO_DO_NOME * perfil;
        let cru = &self.registro[em..em + TAMANHO_DO_NOME];
        if cru.contains(&0xff) {
            return String::new();
        }
        let letras: Vec<_> = cru.as_chunks().0.iter().map(|b| u16::from_be_bytes(*b)).take_while(|l| *l != 0).collect();
        String::from_utf16_lossy(&letras)
    }

    /// Só entram os 16 primeiros caracteres; os que ocupam dois lugares não são partidos ao meio.
    pub fn renomear(&mut self, perfil: usize, nome: &str) {
        let mut cru = [0; TAMANHO_DO_NOME];
        let mut em = 0;
        for c in nome.chars() {
            let mut par = [0; 2];
            let letras = c.encode_utf16(&mut par);
            if em + 2 * letras.len() > cru.len() {
                break;
            }
            for l in letras {
                cru[em..em + 2].copy_from_slice(&l.to_be_bytes());
                em += 2;
            }
        }
        self.por(20 + TAMANHO_DO_NOME * perfil, &cru);
    }

    pub fn ler(&self, campo: Campo, perfil: usize) -> u32 {
        let em = campo.base + campo.passo * perfil;
        match campo.tipo {
            Tipo::Byte => u32::from(self.registro[em]),
            Tipo::Palavra => self.palavra(em),
            Tipo::Bit(bit) => u32::from(self.palavra(em) & bit != 0),
            Tipo::Quinto => {
                let v = f32::from_bits(self.palavra(em));
                #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "limitado a 0..=5")]
                let quintos = if v.is_finite() { (v * 5.0).round().clamp(0.0, 5.0) as u32 } else { 5 };
                quintos
            }
            Tipo::Giro => {
                let ligado = self.palavra(SECAO_DO_GIRO.0 + SECAO_DO_GIRO.1 * perfil) == LIGADO;
                if ligado { u32::from(self.registro[em]) } else { 0 }
            }
        }
    }

    pub fn mudar(&mut self, campo: Campo, perfil: usize, valor: u32) {
        let em = campo.base + campo.passo * perfil;
        let curto = u8::try_from(valor).unwrap_or(u8::MAX);
        match campo.tipo {
            Tipo::Byte => self.registro[em] = curto,
            Tipo::Palavra => self.por(em, &valor.to_le_bytes()),
            Tipo::Bit(bit) => {
                let resto = self.palavra(em) & !bit;
                self.por(em, &(if valor == 0 { resto } else { resto | bit }).to_le_bytes());
            }
            Tipo::Quinto => self.por(em, &(f32::from(curto) / 5.0).to_le_bytes()),
            Tipo::Giro => {
                if valor != 0 && self.ler(campo, perfil) == 0 {
                    self.arrumar_giro(perfil);
                }
                self.registro[em] = curto;
                let marca = if valor == 0 { DESLIGADO } else { LIGADO };
                self.por(SECAO_DO_GIRO.0 + SECAO_DO_GIRO.1 * perfil, &marca.to_le_bytes());
            }
        }
    }

    /// Deixa o perfil pronto para editar: o vazio nasce com os padrões do aplicativo oficial, e a seção que o controle
    /// ignora por estar desligada também.
    pub fn completar(&mut self, perfil: usize) {
        if !self.ligado(perfil) {
            // Desligado ainda guarda os valores; sem a seção dos botões, nunca foi usado.
            if self.palavra(224 + 92 * perfil) != LIGADO {
                self.restaurar_padrao(perfil, &format!("Perfil {}", perfil + 1));
                return;
            }
            self.por(4 * perfil, &LIGADO.to_le_bytes());
        }
        for secao in SECOES {
            if self.palavra(secao.0 + secao.1 * perfil) != LIGADO {
                self.padrao_da_secao(secao, perfil);
            }
        }
    }

    pub fn restaurar_padrao(&mut self, perfil: usize, nome: &str) {
        self.por(4 * perfil, &LIGADO.to_le_bytes());
        self.renomear(perfil, nome);
        for secao in SECOES {
            self.padrao_da_secao(secao, perfil);
        }
        for (campo, valor) in [(GIRO, 0), (GIRO_BOTAO, 0x8000), (GIRO_ACIONAMENTO, 1), (GIRO_SENSIBILIDADE, 10), (GIRO_COMPENSACAO, 40)] {
            self.mudar(campo, perfil, valor);
        }
    }

    /// Perfil feito por outro programa pode trazer lixo no giro desligado; ligar não pode ativá-lo.
    fn arrumar_giro(&mut self, perfil: usize) {
        for (campo, faixa, padrao) in [(GIRO_ACIONAMENTO, 1..=2, 1), (GIRO_SENSIBILIDADE, 1..=10, 10), (GIRO_COMPENSACAO, 0..=100, 40)] {
            if !faixa.contains(&self.ler(campo, perfil)) {
                self.mudar(campo, perfil, padrao);
            }
        }
        if ![0x4000, 0x8000, 0x400, 0x800, 2, 4].contains(&self.ler(GIRO_BOTAO, perfil)) {
            self.mudar(GIRO_BOTAO, perfil, 0x8000);
        }
    }

    pub fn restaurar_botoes(&mut self, perfil: usize) {
        const PADRAO: [u32; 22] = [
            0x2000, 0x1000, 0x10, 0x20, 0x400, 0x800, 0x4000, 0x8000, 2, 4, 8, 1, 0x1_0000, 0x2_0000, 0x200, 0x100, 0x80, 0x40, 0, 0, 0, 0,
        ];
        for (i, codigo) in PADRAO.into_iter().enumerate() {
            self.mudar(funcao(i), perfil, codigo);
        }
    }

    fn padrao_da_secao(&mut self, secao: (usize, usize), perfil: usize) {
        let em = secao.0 + secao.1 * perfil;
        self.por(em, &LIGADO.to_le_bytes());
        match secao.0 {
            116 => MOTORES.iter().for_each(|m| self.mudar(*m, perfil, 5)),
            152 => self.por(em + 4, &[17, 128, 17, 128]),
            176 => self.por(em + 4, &[0, 255, 0, 255]),
            1148 => self.por(em + 4, &[1, 100, 1, 100]),
            200 => self.por(em + 4, &[0; 4]),
            224 => self.restaurar_botoes(perfil),
            1208 => {
                self.mudar(COR_DINAMICA[0], perfil, 0x26_0032);
                self.mudar(COR_DINAMICA[1], perfil, 0x08_4e50);
            }
            1244 => {
                self.mudar(COR_DA_RODA[0], perfil, 0xcc_6200);
                self.mudar(COR_DA_RODA[1], perfil, 0xcc_0000);
                self.mudar(VELOCIDADE_DA_RODA, perfil, 7);
            }
            1292 => (0..LUZES).for_each(|l| self.mudar(cor_da_luz(l), perfil, 0x7e_3200)),
            _ => {
                self.registro[em + 4] = 0;
                (0..MACROS).for_each(|i| self.apagar_macro((perfil, i)));
            }
        }
    }

    fn em_da_macro((perfil, i): Lugar) -> usize {
        508 + SECAO_DAS_MACROS.1 * perfil + 52 * i
    }

    /// A macro desse lugar, se estiver valendo: seção ligada, botão que dispara e ao menos um passo.
    pub fn macro_em(&self, lugar: Lugar) -> Option<Macro> {
        let em = Self::em_da_macro(lugar);
        let botao = self.palavra(em + 40);
        let vale = self.palavra(SECAO_DAS_MACROS.0 + SECAO_DAS_MACROS.1 * lugar.0) == LIGADO
            && (FUNCOES[..GATILHOS_DE_MACRO].iter().any(|(c, _)| *c == botao) || botao == 0x10_0000)
            && self.tamanho_dos_passos(lugar) > 0;
        vale.then(|| Macro { botao, vezes: self.palavra(em + 44), intervalo: self.palavra(em + 48) })
    }

    /// Bytes que os passos ocupam, sem passar do espaço da macro.
    pub fn tamanho_dos_passos(&self, lugar: Lugar) -> usize {
        let em = Self::em_da_macro(lugar) + 34;
        let passos = usize::from(u16::from_le_bytes([self.registro[em], self.registro[em + 1]]));
        passos.min(AREA_DA_MACRO as usize / TAMANHO_DO_PASSO) * TAMANHO_DO_PASSO
    }

    pub fn lugares_com_macro(&self) -> Vec<Lugar> {
        (0..PERFIS).flat_map(|p| (0..MACROS).map(move |i| (p, i))).filter(|l| self.macro_em(*l).is_some()).collect()
    }

    pub fn guardar_passos(&mut self, lugar: Lugar, passos: Vec<u8>) {
        self.macros.insert(lugar, passos);
    }

    pub fn passos(&self, lugar: Lugar) -> Vec<Passo> {
        let cru = self.macros.get(&lugar).map_or(&[][..], Vec::as_slice);
        let dois = |p: &[u8], i: usize| u16::from_le_bytes([p[i], p[i + 1]]);
        cru.as_chunks::<TAMANHO_DO_PASSO>()
            .0
            .iter()
            .map(|p| Passo { ms: dois(p, 0), botoes: dois(p, 2), esquerdo: [p[6], p[7]], direito: [p[8], p[9]] })
            .collect()
    }

    pub fn trocar_passos(&mut self, lugar: Lugar, passos: &[Passo]) {
        let mut cru = Vec::with_capacity(passos.len() * TAMANHO_DO_PASSO);
        for p in passos.iter().take(MAX_PASSOS) {
            cru.extend(p.ms.to_le_bytes());
            cru.extend(p.botoes.to_le_bytes());
            // Gatilho analógico: o aplicativo oficial sempre manda zero.
            cru.extend([0, 0, p.esquerdo[0], p.esquerdo[1], p.direito[0], p.direito[1]]);
        }
        let quantos = u16::try_from(cru.len() / TAMANHO_DO_PASSO).unwrap_or_default();
        let em = Self::em_da_macro(lugar);
        self.por(em + 34, &quantos.to_le_bytes());
        let inicio = u16::try_from(lugar.1).unwrap_or_default() * 4096;
        self.por(em + 36, &inicio.to_le_bytes());
        self.macros.insert(lugar, cru);
        self.contar_macros(lugar.0);
    }

    pub fn mudar_macro(&mut self, lugar: Lugar, m: Macro) {
        let em = Self::em_da_macro(lugar);
        if self.macro_em(lugar).is_none() {
            let nome: Vec<_> = format!("Macro {}", lugar.1 + 1).encode_utf16().flat_map(u16::to_be_bytes).collect();
            self.por(em, &[0; 52]);
            self.por(em, &nome);
        }
        self.por(em + 32, &[3, 0]);
        self.por(em + 40, &m.botao.to_le_bytes());
        self.por(em + 44, &m.vezes.to_le_bytes());
        self.por(em + 48, &m.intervalo.to_le_bytes());
        self.contar_macros(lugar.0);
    }

    pub fn apagar_macro(&mut self, lugar: Lugar) {
        let em = Self::em_da_macro(lugar);
        self.por(em, &[0; 52]);
        self.por(em + 32, &[3]);
        self.macros.remove(&lugar);
        self.contar_macros(lugar.0);
    }

    /// O controle só toca as macros de 0 até a contagem, então ela vai até a última usada.
    fn contar_macros(&mut self, perfil: usize) {
        let quantas = (0..MACROS).rev().find(|i| self.macro_em((perfil, *i)).is_some()).map_or(0, |i| i + 1);
        self.registro[SECAO_DAS_MACROS.0 + SECAO_DAS_MACROS.1 * perfil + 4] = u8::try_from(quantas).unwrap_or_default();
    }

    /// Leva para `nova` só o que esta edição mudou em relação a `base`.
    #[must_use]
    pub fn reaplicar(&self, base: &Self, nova: &Self) -> Self {
        let mut c = nova.clone();
        for (i, b) in self.registro.iter().enumerate().filter(|(i, b)| base.registro[*i] != **b) {
            c.registro[i] = *b;
        }
        for lugar in self.macros.keys().chain(base.macros.keys()) {
            match self.macros.get(lugar) {
                minha if minha == base.macros.get(lugar) => {}
                Some(passos) => drop(c.macros.insert(*lugar, passos.clone())),
                None => drop(c.macros.remove(lugar)),
            }
        }
        c.copiar_ativo(nova);
        c
    }

    /// Esconde uma macro enquanto os passos dela são trocados.
    #[must_use]
    pub fn sem_passos(&self, lugares: &[Lugar]) -> Self {
        let mut c = self.clone();
        for l in lugares {
            c.por(Self::em_da_macro(*l) + 34, &[0; 2]);
        }
        c
    }

    /// Recusa o que o controle não saberia tocar.
    pub fn conferir(&self) -> Result<()> {
        let mut usados = Vec::new();
        for lugar in self.lugares_com_macro() {
            let botao = self.macro_em(lugar).map_or(0, |m| m.botao);
            let nome = nome_da_funcao(botao);
            ensure!(!usados.contains(&(lugar.0, botao)), "duas macros do perfil {} usam o botão {nome}", lugar.0 + 1);
            usados.push((lugar.0, botao));
        }
        self.conferir_passos()
    }

    fn conferir_passos(&self) -> Result<()> {
        for lugar in self.lugares_com_macro() {
            let passos = self.macros.get(&lugar).map_or(0, Vec::len);
            ensure!(passos == self.tamanho_dos_passos(lugar), "a macro {} do perfil {} está incompleta", lugar.1 + 1, lugar.0 + 1);
        }
        Ok(())
    }

    /// Bytes a gravar para sair de `atual`, com a soma de verificação refeita como no aplicativo oficial.
    pub fn trecho_a_gravar(&mut self, atual: &Self) -> Option<std::ops::Range<usize>> {
        let trecho = diferenca(&self.registro, &atual.registro)?;
        self.por(CRC, &u32::from(crc16(&self.registro)).to_le_bytes());
        Some(trecho)
    }

    /// Arquivo de backup: o registro e, em seguida, perfil, posição, tamanho e passos de cada macro.
    pub fn em_bytes(&self) -> Vec<u8> {
        let mut b = self.registro.clone();
        for ((perfil, i), passos) in &self.macros {
            b.extend([*perfil, *i].map(|v| u8::try_from(v).unwrap_or_default()));
            b.extend(u16::try_from(passos.len()).unwrap_or_default().to_le_bytes());
            b.extend(passos);
        }
        b
    }

    pub fn de_bytes(b: &[u8]) -> Result<Self> {
        let (registro, mut resto) = b.split_at_checked(TAMANHO).context("backup cortado")?;
        let mut c = Self::nova(registro.to_vec())?;
        while let [perfil, i, a, z, cauda @ ..] = resto {
            let lugar = (usize::from(*perfil), usize::from(*i));
            ensure!(lugar.0 < PERFIS && lugar.1 < MACROS, "macro fora do lugar no backup");
            let (passos, proximo) = cauda.split_at_checked(usize::from(u16::from_le_bytes([*a, *z]))).context("backup cortado")?;
            c.macros.insert(lugar, passos.to_vec());
            resto = proximo;
        }
        ensure!(resto.is_empty(), "sobra no fim do backup");
        // Só a integridade: um estado que o programa não gravaria ainda precisa aparecer na lista.
        c.conferir_passos()?;
        Ok(c)
    }
}

/// Do primeiro ao último byte diferente, sem contar a soma de verificação nem o perfil em uso.
fn diferenca(a: &[u8], b: &[u8]) -> Option<std::ops::Range<usize>> {
    let conta = |i: &usize| a[*i] != b[*i] && !(CRC..CRC + 4).contains(i) && !(PERFIL_ATIVO..PERFIL_ATIVO + 2).contains(i);
    let primeiro = (0..a.len()).find(conta)?;
    let ultimo = (0..a.len()).rfind(conta)?;
    Some(primeiro..ultimo + 1)
}

/// CRC-16/MODBUS, dos pacotes e do registro.
pub fn crc16(dados: &[u8]) -> u16 {
    dados.iter().fold(0xffff, |c, b| (0..8).fold(c ^ u16::from(*b), |c, _| if c & 1 == 1 { c >> 1 ^ 0xa001 } else { c >> 1 }))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Controle que nunca teve perfil: memória apagada, já no X-input e no padrão de fábrica.
    pub(crate) fn de_fabrica() -> Configuracao {
        let mut r = vec![0xff; TAMANHO];
        r[MODO..MODO + 4].copy_from_slice(&[3, 0, 3, 0]);
        Configuracao::nova(r).unwrap()
    }

    pub(crate) const PASSO: Passo = Passo { ms: 40, botoes: 0x2000, esquerdo: [127; 2], direito: [0, 255] };

    #[test]
    fn crc_segue_o_modbus() {
        assert_eq!(crc16(b"123456789"), 0x4b37);
    }

    #[test]
    fn so_aceita_registro_inteiro_do_xinput() {
        assert!(Configuracao::nova(vec![0; 10]).is_err());
        assert!(Configuracao::nova(vec![0; TAMANHO]).is_err());
    }

    #[test]
    fn cada_campo_muda_so_o_proprio_perfil() {
        let mut campos = vec![TROCAR_ANALOGICOS, TROCAR_GATILHOS, TROCAR_DIRECIONAL, GATILHOS_VIBRAM, GIRO, GIRO_BOTAO];
        campos.extend([GIRO_ACIONAMENTO, GIRO_SENSIBILIDADE, GIRO_COMPENSACAO, VELOCIDADE_DA_RODA]);
        campos.extend(MOTORES.into_iter().chain(INVERTER).chain(COR_DINAMICA).chain(COR_DA_RODA));
        campos.extend(ANALOGICOS.into_iter().chain(GATILHOS).chain(VIBRACAO_DOS_GATILHOS).flatten());
        campos.extend((0..FISICOS.len()).map(funcao).chain((0..LUZES).map(cor_da_luz)));
        let mut base = de_fabrica();
        (0..PERFIS).for_each(|p| base.completar(p));
        for perfil in 0..PERFIS {
            for (n, campo) in campos.iter().enumerate() {
                let mut c = base.clone();
                let novo = u32::from(base.ler(*campo, perfil) != 1);
                c.mudar(*campo, perfil, novo);
                assert_eq!(c.ler(*campo, perfil), novo, "campo {n}");
                for (m, outro) in campos.iter().enumerate() {
                    for p in 0..PERFIS {
                        if (m, p) != (n, perfil) {
                            assert_eq!(c.ler(*outro, p), base.ler(*outro, p), "campo {n} do perfil {perfil} mexeu no {m} do {p}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn perfil_vazio_nasce_com_os_padroes_e_nao_toca_nos_outros() {
        let antes = de_fabrica();
        let mut c = antes.clone();
        c.completar(1);
        assert!(c.ligado(1) && !c.ligado(0) && !c.ligado(2));
        assert_eq!(c.nome(1), "Perfil 2");
        assert_eq!([0, 6, 11, 18].map(|b| c.ler(funcao(b), 1)), [0x2000, 0x4000, 1, 0]);
        assert_eq!((c.ler(MOTORES[0], 1), c.ler(GIRO, 1)), (5, 0));
        assert_eq!(c.registro[..4], antes.registro[..4]);
        assert_eq!(c.registro[116..128], antes.registro[116..128], "vibração do perfil 1");
        assert_eq!(c.registro[1492..], antes.registro[1492..], "luzes do perfil 3");
    }

    #[test]
    fn bits_desconhecidos_das_opcoes_sobrevivem() {
        let mut c = de_fabrica();
        c.completar(0);
        c.por(204, &0x4000_0040_u32.to_le_bytes());
        c.mudar(TROCAR_ANALOGICOS, 0, 1);
        assert_eq!(c.palavra(204), 0x4000_0050);
        c.mudar(TROCAR_ANALOGICOS, 0, 0);
        assert_eq!(c.palavra(204), 0x4000_0040);
    }

    #[test]
    fn nome_vai_em_utf16_e_corta_sem_partir_caractere() {
        let mut c = de_fabrica();
        c.renomear(0, "Corrida é");
        assert_eq!((c.nome(0).as_str(), &c.registro[20..24]), ("Corrida é", &[0, b'C', 0, b'o'][..]));
        c.renomear(0, "123456789012345🎮");
        assert_eq!(c.nome(0), "123456789012345");
    }

    #[test]
    fn grava_so_o_trecho_que_mudou_e_ignora_troca_de_perfil() {
        let mut atual = de_fabrica();
        atual.completar(0);
        let mut c = atual.clone();
        c.registro[PERFIL_ATIVO] = 0;
        assert!(c.igual(&atual));
        assert_eq!(c.trecho_a_gravar(&atual), None);
        c.mudar(ANALOGICOS[0][0], 0, 5);
        c.mudar(ANALOGICOS[1][0], 0, 5);
        assert_eq!(c.trecho_a_gravar(&atual), Some(156..159));
    }

    #[test]
    fn macro_conta_ate_a_ultima_usada_e_volta_do_backup() {
        let mut c = de_fabrica();
        c.completar(0);
        let m = Macro { botao: 0x200_0000, vezes: 2, intervalo: 100 };
        c.mudar_macro((0, 2), m);
        assert_eq!(c.macro_em((0, 2)), None, "sem passos ela não vale");
        c.trocar_passos((0, 2), &[PASSO; 3]);
        assert_eq!((c.macro_em((0, 2)), c.registro[504]), (Some(m), 3));
        assert_eq!(c.passos((0, 2)), [PASSO; 3]);
        assert_eq!(Configuracao::de_bytes(&c.em_bytes()).unwrap(), c);
        assert!(Configuracao::de_bytes(&c.em_bytes()[..TAMANHO + 9]).is_err());

        c.mudar_macro((0, 0), m);
        c.trocar_passos((0, 0), &[PASSO]);
        assert!(c.conferir().is_err(), "mesmo botão em duas macros");
        c.apagar_macro((0, 2));
        assert_eq!((c.lugares_com_macro(), c.registro[504]), (vec![(0, 0)], 1));
        c.conferir().unwrap();
    }

    #[test]
    fn combinacao_tem_nome_e_codigo_estranho_nao_some() {
        assert_eq!(nome_da_funcao(0x3000), "A + B");
        assert_eq!(nome_da_funcao(0), "Nenhuma");
        assert_eq!(nome_da_funcao(0x1000_0001), "Outra (0x10000001)");
    }

    #[test]
    fn desligar_e_religar_guarda_os_valores() {
        let mut c = de_fabrica();
        c.completar(0);
        c.renomear(0, "Corrida");
        c.mudar(funcao(18), 0, 0x3000);
        let antes = c.clone();
        c.desligar(0);
        assert!(!c.ligado(0));
        c.completar(0);
        assert_eq!(c, antes);
    }

    #[test]
    fn ligar_o_giro_troca_o_lixo_e_respeita_o_que_vale() {
        let mut c = de_fabrica();
        c.completar(0);
        for (campo, valor) in [(GIRO_BOTAO, u32::MAX), (GIRO_ACIONAMENTO, 255), (GIRO_SENSIBILIDADE, 3), (GIRO_COMPENSACAO, 255)] {
            c.mudar(campo, 0, valor);
        }
        c.mudar(GIRO, 0, 1);
        assert_eq!([GIRO, GIRO_BOTAO, GIRO_ACIONAMENTO, GIRO_SENSIBILIDADE, GIRO_COMPENSACAO].map(|g| c.ler(g, 0)), [1, 0x8000, 1, 3, 40]);
    }

    #[test]
    fn edicao_pendente_nao_desfaz_a_mudanca_de_fora() {
        let mut base = de_fabrica();
        base.completar(0);
        base.completar(1);
        let (mut minha, mut fora) = (base.clone(), base.clone());
        minha.mudar(MOTORES[0], 0, 1);
        minha.mudar_macro((0, 0), Macro { botao: 0x200_0000, vezes: 1, intervalo: 0 });
        minha.trocar_passos((0, 0), &[PASSO]);
        fora.mudar(MOTORES[0], 1, 2);
        let junta = minha.reaplicar(&base, &fora);
        assert_eq!((junta.ler(MOTORES[0], 0), junta.ler(MOTORES[0], 1)), (1, 2));
        assert_eq!(junta.passos((0, 0)), [PASSO]);
        junta.conferir().unwrap();
    }

    #[test]
    fn backup_com_botao_repetido_ainda_abre() {
        let mut c = de_fabrica();
        c.completar(0);
        for i in 0..2 {
            c.mudar_macro((0, i), Macro { botao: 0x200_0000, vezes: 1, intervalo: 0 });
            c.trocar_passos((0, i), &[PASSO]);
        }
        assert!(c.conferir().is_err());
        assert_eq!(Configuracao::de_bytes(&c.em_bytes()).unwrap(), c);
    }
}
