//! Página de calibração: escolha, passo a passo, gravação e backups.
use super::desenho::{self, Quadro};
use super::linha;
use super::testes::texto_do_centro;
use crate::controle::backup::Backup;
use crate::controle::calibracao::{AMOSTRAS_DO_CENTRO, Fase};
use crate::controle::medidas::Analogico;
use crate::controle::trabalhador::{Foto, Pedido, Trabalhador, VOLTAS_DO_ALCANCE};
use adw::prelude::*;
use adw::{glib, gtk};
use std::cell::RefCell;
use std::rc::Rc;

const CANTOS: [&str; 4] = ["superior esquerdo", "superior direito", "inferior esquerdo", "inferior direito"];

pub(super) struct Pagina {
    pub(super) raiz: gtk::Stack,
    trabalhador: Rc<Trabalhador>,
    pendente: adw::PreferencesGroup,
    medida: adw::ActionRow,
    grupo_backups: adw::PreferencesGroup,
    backups: RefCell<(Vec<Backup>, Vec<adw::ActionRow>)>,
    titulo: gtk::Label,
    instrucao: gtk::Label,
    quadros: [Quadro<Analogico>; 2],
    progresso: gtk::ProgressBar,
    avancar: gtk::Button,
}

fn pedir(b: &gtk::Button, t: &Rc<Trabalhador>, p: Pedido) {
    let t = Rc::clone(t);
    b.connect_clicked(move |_| t.pedir(p.clone()));
}

fn rotulo(classe: &str) -> gtk::Label {
    gtk::Label::builder().wrap(true).justify(gtk::Justification::Center).css_classes([classe]).build()
}

impl Pagina {
    pub(super) fn nova(t: &Rc<Trabalhador>, estreita: &adw::Breakpoint) -> Self {
        let escolha = adw::PreferencesGroup::builder()
            .title("Calibrar")
            .description("Um backup é salvo antes. A mudança é temporária até você gravar: desligar o controle a descarta.")
            .build();
        for (nome, texto, fase) in [
            ("Centro", "Corrige o analógico que anda sozinho", Fase::Centro { amostras: 0 }),
            ("Alcance", "Corrige o analógico que não chega ao fim. Faça depois do centro.", Fase::Alcance),
        ] {
            let b = gtk::Button::with_label("Começar");
            pedir(&b, t, Pedido::Iniciar(fase));
            escolha.add(&linha(nome, texto, &[&b]));
        }

        let desfazer = gtk::Button::with_label("Desfazer");
        pedir(&desfazer, t, Pedido::Desfazer);
        let gravar = gtk::Button::builder().label("Gravar…").css_classes(["suggested-action"]).build();
        let dele = Rc::clone(t);
        gravar.connect_clicked(move |b| confirmar_gravacao(b, &dele));
        let medida = linha("Resultado", "", &[&desfazer, &gravar]);
        let pendente = adw::PreferencesGroup::builder()
            .title("Mudança ainda não gravada")
            .description("Confira o centro aqui e o alcance na aba Testes antes de gravar.")
            .build();
        pendente.add(&medida);
        let grupo_backups = adw::PreferencesGroup::builder().title("Backups deste controle").build();
        let livre = super::colunas(estreita, &[escolha.upcast_ref(), pendente.upcast_ref()], &[grupo_backups.upcast_ref()]);

        let (titulo, instrucao) = (rotulo("title-1"), rotulo("body"));
        let quadros = ["Analógico esquerdo", "Analógico direito"].map(desenho::analogico);
        let lado_a_lado = gtk::Box::builder().spacing(24).homogeneous(true).build();
        for q in &quadros {
            lado_a_lado.append(&q.area);
        }
        let progresso = gtk::ProgressBar::builder().show_text(true).build();
        let cancelar = gtk::Button::builder().label("Cancelar").css_classes(["pill"]).build();
        pedir(&cancelar, t, Pedido::Desfazer);
        let avancar = gtk::Button::builder().css_classes(["pill", "suggested-action"]).build();
        pedir(&avancar, t, Pedido::Avancar);
        let botoes = gtk::Box::builder().spacing(12).halign(gtk::Align::Center).build();
        botoes.append(&cancelar);
        botoes.append(&avancar);
        let andamento = super::colunas(
            estreita,
            &[lado_a_lado.upcast_ref()],
            &[titulo.upcast_ref(), instrucao.upcast_ref(), progresso.upcast_ref(), botoes.upcast_ref()],
        );

        let raiz = gtk::Stack::builder().transition_type(gtk::StackTransitionType::Crossfade).build();
        raiz.add_named(&livre, Some("livre"));
        raiz.add_named(&andamento, Some("andamento"));
        let trabalhador = Rc::clone(t);
        Self {
            raiz,
            trabalhador,
            pendente,
            medida,
            grupo_backups,
            backups: RefCell::default(),
            titulo,
            instrucao,
            quadros,
            progresso,
            avancar,
        }
    }

    pub(super) fn atualizar(&self, foto: &Foto) {
        if !self.raiz.is_mapped() {
            return;
        }
        self.listar_backups(&foto.backups);
        self.pendente.set_visible(foto.pendente);
        let m = &foto.medidas;
        self.medida.set_subtitle(&format!("Esquerdo: {}\nDireito: {}", texto_do_centro(&m.esquerdo), texto_do_centro(&m.direito)));
        self.raiz.set_visible_child_name(if foto.fase == Fase::Livre { "livre" } else { "andamento" });
        if foto.fase == Fase::Livre {
            return;
        }
        for (q, a) in self.quadros.iter().zip([&m.esquerdo, &m.direito]) {
            q.mostrar(a.clone());
        }
        self.avancar.set_sensitive(foto.pode_avancar);
        let (titulo, instrucao, fracao, andamento, botao) = if let Fase::Centro { amostras } = foto.fase {
            let canto = CANTOS[usize::from(amostras).min(CANTOS.len() - 1)];
            (
                "Calibrar o centro",
                format!("Empurre os dois analógicos para o canto {canto} e solte. Quando pararem, clique em Continuar."),
                f64::from(amostras) / f64::from(AMOSTRAS_DO_CENTRO),
                format!("{amostras} de {AMOSTRAS_DO_CENTRO} cantos"),
                "Continuar",
            )
        } else {
            let [e, d] = [m.esquerdo.voltas, m.direito.voltas].map(|v| v.min(VOLTAS_DO_ALCANCE));
            (
                "Calibrar o alcance",
                "Gire os dois analógicos devagar, encostados na borda, até o botão Concluir liberar.".to_owned(),
                f64::from(e + d) / f64::from(2 * VOLTAS_DO_ALCANCE),
                format!("Esquerdo {e} de {VOLTAS_DO_ALCANCE} voltas, direito {d} de {VOLTAS_DO_ALCANCE}"),
                "Concluir",
            )
        };
        self.titulo.set_label(titulo);
        self.instrucao.set_label(&instrucao);
        self.progresso.set_fraction(fracao);
        self.progresso.set_text(Some(&andamento));
        self.avancar.set_label(botao);
    }

    fn listar_backups(&self, novos: &[Backup]) {
        let mut atual = self.backups.borrow_mut();
        super::mostrar_coluna(&self.grupo_backups, !novos.is_empty());
        if atual.0 == novos {
            return;
        }
        for l in atual.1.drain(..) {
            self.grupo_backups.remove(&l);
        }
        for (i, b) in novos.iter().enumerate() {
            let texto = if i + 1 == novos.len() { "O mais antigo. " } else { "" };
            let restaurar = gtk::Button::with_label("Aplicar");
            pedir(&restaurar, &self.trabalhador, Pedido::Restaurar(b.ajuste));
            let l = linha(&data(b.quando), &format!("{texto}Aplica de forma temporária, até você gravar"), &[&restaurar]);
            self.grupo_backups.add(&l);
            atual.1.push(l);
        }
        atual.0 = novos.to_vec();
    }
}

pub(super) fn data(quando: u64) -> String {
    i64::try_from(quando)
        .ok()
        .and_then(|s| glib::DateTime::from_unix_local(s).ok())
        .and_then(|d| d.format("%d/%m/%Y às %H:%M:%S").ok())
        .map_or_else(|| "Data desconhecida".into(), Into::into)
}

fn confirmar_gravacao(pai: &gtk::Button, t: &Rc<Trabalhador>) {
    let d = adw::AlertDialog::new(
        Some("Gravar a calibração no controle?"),
        Some("Ela substitui a calibração guardada na memória do controle e vale também no PS5. O backup continua neste computador."),
    );
    d.add_responses(&[("cancelar", "Cancelar"), ("gravar", "Gravar")]);
    d.set_response_appearance("gravar", adw::ResponseAppearance::Suggested);
    d.set_close_response("cancelar");
    let t = Rc::clone(t);
    d.connect_response(Some("gravar"), move |_, _| t.pedir(Pedido::Gravar));
    d.present(Some(pai));
}
