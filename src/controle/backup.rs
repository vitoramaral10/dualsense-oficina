//! Backups em `~/.local/share/dualsense-oficina`, um arquivo por versão: a calibração do DualSense e a configuração do 8BitDo.
use super::calibracao::Ajuste;
use super::configuracao::Configuracao;
use anyhow::{Context, Result};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Backup {
    /// Segundos desde 1970.
    pub quando: u64,
    pub ajuste: Ajuste,
}

pub fn pasta() -> Result<PathBuf> {
    let dados = std::env::var_os("XDG_DATA_HOME").filter(|v| !v.is_empty()).map(PathBuf::from);
    let base = dados.or_else(|| std::env::home_dir().map(|h| h.join(".local/share"))).context("não achei a pasta do usuário")?;
    Ok(base.join("dualsense-oficina"))
}

/// Só letras e números do endereço do controle entram no nome do arquivo.
fn prefixo(controle: &str) -> String {
    controle.chars().filter(char::is_ascii_alphanumeric).collect::<String>() + "-"
}

/// Guarda o ajuste, a menos que o backup mais recente já seja igual.
pub fn salvar(pasta: &Path, controle: &str, ajuste: &Ajuste) -> Result<()> {
    if listar(pasta, controle).first().is_some_and(|b| b.ajuste == *ajuste) {
        return Ok(());
    }
    let texto = ajuste.iter().map(ToString::to_string).collect::<Vec<_>>().join(" ") + "\n";
    criar(pasta, &prefixo(controle), ".txt", texto.as_bytes())
}

fn criar(pasta: &Path, prefixo: &str, final_: &str, conteudo: &[u8]) -> Result<()> {
    fs::create_dir_all(pasta).with_context(|| format!("criar {}", pasta.display()))?;
    let mut quando = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
    let mut arquivo = loop {
        // create_new: um backup nunca sobrescreve outro.
        let caminho = pasta.join(format!("{prefixo}{quando}{final_}"));
        match OpenOptions::new().write(true).create_new(true).open(&caminho) {
            Ok(a) => break a,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => quando += 1,
            Err(e) => return Err(e).with_context(|| format!("criar {}", caminho.display())),
        }
    };
    arquivo.write_all(conteudo)?;
    arquivo.sync_all()?;
    Ok(())
}

/// O que `abrir` entender dos arquivos com esse nome, do mais novo para o mais velho.
fn abrir_todos<T>(pasta: &Path, prefixo: &str, final_: &str, abrir: impl Fn(Vec<u8>) -> Option<T>) -> Vec<(u64, T)> {
    let mut achados: Vec<_> = fs::read_dir(pasta)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let nome = e.file_name().into_string().ok()?;
            let quando = nome.strip_prefix(prefixo)?.strip_suffix(final_)?.parse().ok()?;
            Some((quando, abrir(fs::read(e.path()).ok()?)?))
        })
        .collect();
    achados.sort_by_key(|(quando, _)| std::cmp::Reverse(*quando));
    achados
}

/// Backups deste controle, do mais novo para o mais velho; arquivo ilegível fica de fora.
pub fn listar(pasta: &Path, controle: &str) -> Vec<Backup> {
    let ler = |b: Vec<u8>| {
        let numeros = String::from_utf8(b).ok()?.split_whitespace().map(str::parse).collect::<Result<Vec<u16>, _>>().ok()?;
        numeros.try_into().ok()
    };
    abrir_todos(pasta, &prefixo(controle), ".txt", ler).into_iter().map(|(quando, ajuste)| Backup { quando, ajuste }).collect()
}

// shortcut: o 8BitDo não informa número de série pelo receptor, então dois deles dividem a mesma lista; separar se alguém tiver dois.
const DO_8BITDO: (&str, &str) = ("8bitdo-ultimate2-", ".bin");

/// Guarda a configuração, a menos que o backup mais recente já seja igual.
pub fn salvar_configuracao(pasta: &Path, c: &Configuracao) -> Result<()> {
    if listar_configuracoes(pasta).first().is_some_and(|(_, b)| b.igual(c)) {
        return Ok(());
    }
    criar(pasta, DO_8BITDO.0, DO_8BITDO.1, &c.em_bytes())
}

pub fn listar_configuracoes(pasta: &Path) -> Vec<(u64, Configuracao)> {
    abrir_todos(pasta, DO_8BITDO.0, DO_8BITDO.1, |b| Configuracao::de_bytes(&b).ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guarda_sem_repetir_sem_sobrescrever_e_sem_misturar_controles() {
        let pasta = std::env::temp_dir().join(format!("dualsense-oficina-{}", std::process::id()));
        let (a, b) = ([1; 12], [2; 12]);
        salvar(&pasta, "58:10", &a).unwrap();
        salvar(&pasta, "58:10", &a).unwrap();
        salvar(&pasta, "58:10", &b).unwrap();
        salvar(&pasta, "58:10", &a).unwrap();
        salvar(&pasta, "99:99", &b).unwrap();
        fs::write(pasta.join("5810-1.txt"), "1 2 lixo").unwrap();
        let obtido: Vec<_> = listar(&pasta, "58:10").into_iter().map(|b| b.ajuste).collect();
        fs::remove_dir_all(&pasta).unwrap();
        assert_eq!(obtido, [a, b, a]);
    }

    #[test]
    fn configuracao_volta_igual_e_nao_repete() {
        let pasta = std::env::temp_dir().join(format!("dualsense-oficina-8bitdo-{}", std::process::id()));
        let a = super::super::configuracao::tests::de_fabrica();
        let mut b = a.clone();
        b.completar(0);
        for c in [&a, &a, &b] {
            salvar_configuracao(&pasta, c).unwrap();
        }
        fs::write(pasta.join("8bitdo-ultimate2-1.bin"), "lixo").unwrap();
        let obtido: Vec<_> = listar_configuracoes(&pasta).into_iter().map(|(_, c)| c).collect();
        fs::remove_dir_all(&pasta).unwrap();
        assert_eq!(obtido, [b, a]);
    }
}
