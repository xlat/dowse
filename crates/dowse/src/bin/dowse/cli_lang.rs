//! CLI 的语言选择与帮助文案翻译。
//!
//! 中文帮助直接来自 `main.rs` 里 clap 定义上的文档注释；英文和法文在 [`HELP`]
//! 里按路径登记。新增子命令或参数时漏登记，会被本文件的测试拦下。

use std::ffi::OsString;

use clap::{Arg, ArgAction, Command};
use dowse::i18n::Lang;

/// 决定界面语言：`--lang` > `DOWSE_LANG` > 系统界面语言。取值无效时顺延到下一级
/// （无效的 `--lang` 随后会被 clap 报错）。
///
/// 要赶在 clap 解析之前跑，因为 `--help` 的输出本身就得用对语言。
pub(crate) fn resolve(args: impl Iterator<Item = OsString>, env: Option<&str>) -> Lang {
    lang_from_args(args)
        .or_else(|| env.and_then(Lang::from_tag))
        .unwrap_or_else(Lang::detect_system)
}

fn lang_from_args(mut args: impl Iterator<Item = OsString>) -> Option<Lang> {
    while let Some(arg) = args.next() {
        let Some(arg) = arg.to_str() else { continue };
        if arg == "--" {
            return None;
        }
        if arg == "--lang" {
            return args.next()?.to_str().and_then(Lang::from_tag);
        }
        if let Some(value) = arg.strip_prefix("--lang=") {
            return Lang::from_tag(value);
        }
    }
    None
}

/// 把整棵命令树的帮助换成指定语言；中文是源文案，原样返回。
pub(crate) fn localize(cmd: Command, lang: Lang) -> Command {
    match lang {
        Lang::Zh => cmd,
        Lang::En | Lang::Fr => localize_at(cmd, "", lang),
    }
}

fn help_for(path: &str, lang: Lang) -> Option<&'static str> {
    HELP.iter()
        .find(|(key, ..)| *key == path)
        .map(|&(_, en, fr)| if lang == Lang::Fr { fr } else { en })
}

fn localize_at(mut cmd: Command, path: &str, lang: Lang) -> Command {
    if let Some(text) = help_for(path, lang) {
        // 带示例的长说明只是在简介后面多一段，示例本身不用翻译。
        let example = cmd
            .get_long_about()
            .map(ToString::to_string)
            .and_then(|long| Some(long[long.find('`')?..].to_string()));
        cmd = cmd.about(text);
        if let Some(example) = example {
            let label = if lang == Lang::Fr {
                "Exemple :"
            } else {
                "Example:"
            };
            cmd = cmd.long_about(format!("{text}\n\n{label} {example}"));
        }
    }
    cmd = cmd.mut_args(
        |arg| match help_for(&format!("{path}:{}", arg.get_id()), lang) {
            Some(text) => arg.help(text),
            None => arg,
        },
    );
    if lang == Lang::Fr {
        cmd = localize_clap_builtins_fr(cmd, path.is_empty());
    }
    cmd.mut_subcommands(|sub| {
        let sub_path = format!("{path} {}", sub.get_name());
        localize_at(sub, sub_path.trim_start(), lang)
    })
}

/// clap 自带的英文框架文案（用法、命令标题、`-h`/`-V` 说明）换成法文。
fn localize_clap_builtins_fr(cmd: Command, is_root: bool) -> Command {
    let mut cmd = cmd
        .help_template("{about-with-newline}\nUtilisation : {usage}\n\n{all-args}")
        .subcommand_help_heading("Commandes")
        .disable_help_flag(true)
        .arg(
            Arg::new("help")
                .short('h')
                .long("help")
                .action(ArgAction::Help)
                .help("Afficher l'aide"),
        );
    if is_root {
        cmd = cmd.disable_version_flag(true).arg(
            Arg::new("version")
                .short('V')
                .long("version")
                .action(ArgAction::Version)
                .help("Afficher la version"),
        );
    }
    cmd
}

/// `(路径, 英文, 法文)`。路径是空格分隔的子命令名，参数再接 `:参数 id`；
/// 空路径是程序本身。
#[rustfmt::skip]
const HELP: &[(&str, &str, &str)] = &[
    (
        "",
        "Dowse: full-disk local search for Windows",
        "Dowse : recherche locale sur tout le disque pour Windows",
    ),
    (
        ":lang",
        "Display language (zh / en / fr). Default: the DOWSE_LANG environment variable, then the system language",
        "Langue d'affichage (zh / en / fr). Par défaut : la variable d'environnement DOWSE_LANG, puis la langue du système",
    ),
    (
        "index",
        "Build a new index from scratch for one folder",
        "Créer un nouvel index à partir de zéro pour un dossier",
    ),
    (
        "index:dir",
        "Folder to index",
        "Dossier à indexer",
    ),
    (
        "index:gitignore",
        "Whether this folder honors .gitignore (true/false, default: the global rule)",
        "Respecter .gitignore pour ce dossier (true/false, par défaut : la règle globale)",
    ),
    (
        "index:ocr",
        "Whether to run offline OCR on images and scanned PDFs in this folder (true/false, default: on)",
        "Activer l'OCR hors ligne des images et des PDF numérisés de ce dossier (true/false, activé par défaut)",
    ),
    (
        "index:force",
        "Allow replacing a global index with other folders, or writing a temporary directory into it",
        "Autoriser le remplacement d'un index global contenant d'autres dossiers, ou l'écriture d'un dossier temporaire dans cet index",
    ),
    (
        "add",
        "Add a folder to the existing index without touching the other registered folders (`index` rebuilds everything from scratch)",
        "Ajouter un dossier à l'index existant sans toucher aux autres dossiers enregistrés (`index` recrée tout à partir de zéro)",
    ),
    (
        "add:dir",
        "Folder to add and index",
        "Dossier à ajouter et à indexer",
    ),
    (
        "add:gitignore",
        "Whether this folder honors .gitignore (true/false, default: the global rule)",
        "Respecter .gitignore pour ce dossier (true/false, par défaut : la règle globale)",
    ),
    (
        "add:ocr",
        "Whether to run offline OCR on images and scanned PDFs in this folder (true/false, default: on)",
        "Activer l'OCR hors ligne des images et des PDF numérisés de ce dossier (true/false, activé par défaut)",
    ),
    (
        "inspect",
        "Dry run: estimate what would be indexed and find the largest folders and files, without reading contents or running OCR",
        "Estimation à blanc : évaluer ce qui serait indexé et repérer les plus gros dossiers et fichiers, sans lire les contenus ni lancer l'OCR",
    ),
    (
        "inspect:dir",
        "Folder to inspect",
        "Dossier à examiner",
    ),
    (
        "inspect:gitignore",
        "Whether the dry run honors .gitignore (true/false, default: the current rule)",
        "Respecter .gitignore pendant l'estimation (true/false, par défaut : la règle actuelle)",
    ),
    (
        "inspect:ocr",
        "Whether the dry run includes image OCR (true/false, default: on)",
        "Inclure l'OCR des images dans l'estimation (true/false, activé par défaut)",
    ),
    (
        "inspect:top",
        "How many of the largest folders and files to show",
        "Nombre de plus gros dossiers et fichiers à afficher",
    ),
    (
        "inspect:json",
        "Print the full report as JSON",
        "Afficher le rapport complet en JSON",
    ),
    (
        "roots",
        "Show or change the options of registered folders (.gitignore / offline OCR), or manage those folders",
        "Voir ou modifier les options des dossiers enregistrés (.gitignore / OCR hors ligne), ou gérer ces dossiers",
    ),
    (
        "search",
        "Search the index",
        "Rechercher dans l'index",
    ),
    (
        "search:query",
        "Words to search for. Separate words with spaces or commas (all must match), and use \"...\" for an exact phrase. Operators: text:word / content:word (body or OCR text only), path:word (in the path), mtime:>2026-01-01 / mtime:<=2026-07 (modification date, > >= < <=, YYYY-MM-DD or YYYY-MM), size:>10mb / size:<500kb (kb/mb/gb), uppercase OR between groups, -word or NOT word to exclude. Quote values with spaces, e.g. text:\"dark mode\" or path:\"my documents\"",
        "Mots à chercher. Séparez-les par des espaces ou des virgules (tous doivent correspondre) et utilisez \"...\" pour une expression exacte. Opérateurs : text:mot / content:mot (contenu ou texte OCR seulement), path:mot (dans le chemin), mtime:>2026-01-01 / mtime:<=2026-07 (date de modification, > >= < <=, AAAA-MM-JJ ou AAAA-MM), size:>10mb / size:<500kb (kb/mb/gb), OR en majuscules entre deux groupes, -mot ou NOT mot pour exclure. Mettez entre guillemets les valeurs avec espaces, par exemple text:\"mode sombre\" ou path:\"mes documents\"",
    ),
    (
        "search:limit",
        "Maximum number of results",
        "Nombre maximal de résultats",
    ),
    (
        "search:ext",
        "Only keep these extensions (no dot, comma-separated, e.g. md,pdf,txt)",
        "Ne garder que ces extensions (sans point, séparées par des virgules, par exemple md,pdf,txt)",
    ),
    (
        "search:exclude_ext",
        "Leave out these extensions (no dot, comma-separated, e.g. csv,log,json)",
        "Écarter ces extensions (sans point, séparées par des virgules, par exemple csv,log,json)",
    ),
    (
        "search:sort",
        "Sort order: relevance (default) / mtime_desc / mtime_asc / size_desc",
        "Ordre de tri : relevance (par défaut) / mtime_desc / mtime_asc / size_desc",
    ),
    (
        "status",
        "Show the index location, document count, size on disk, registered folders, last update and current rules",
        "Afficher l'emplacement de l'index, le nombre de documents, la taille sur le disque, les dossiers enregistrés, la dernière mise à jour et les règles actuelles",
    ),
    (
        "rules",
        "Show, change, import or export the index rules (with built-in presets)",
        "Voir, modifier, importer ou exporter les règles d'indexation (avec des préréglages intégrés)",
    ),
    (
        "watch",
        "Watch files in the foreground and print events and committed batches as they happen (for debugging), Ctrl+C to quit",
        "Surveiller les fichiers au premier plan et afficher en direct les événements et les lots enregistrés (pour le débogage), Ctrl+C pour quitter",
    ),
    (
        "watch:dir",
        "Folder to watch (default: the registered folders)",
        "Dossier à surveiller (par défaut : les dossiers enregistrés)",
    ),
    (
        "mcp",
        "Start the read-only MCP server (stdio), which gives AI agents access to the local index",
        "Lancer le serveur MCP en lecture seule (stdio), qui donne accès à l'index local aux agents IA",
    ),
    (
        "roots list",
        "List the registered folders and their current options",
        "Lister les dossiers enregistrés et leurs options actuelles",
    ),
    (
        "roots set",
        "Change the .gitignore / offline OCR options of a registered folder",
        "Modifier les options .gitignore / OCR hors ligne d'un dossier enregistré",
    ),
    (
        "roots set:dir",
        "Path of the registered folder",
        "Chemin du dossier enregistré",
    ),
    (
        "roots set:gitignore",
        "Whether to honor .gitignore (true/false)",
        "Respecter .gitignore (true/false)",
    ),
    (
        "roots set:ocr",
        "Whether to run offline OCR (true/false)",
        "Activer l'OCR hors ligne (true/false)",
    ),
    (
        "roots set:reconcile",
        "Sync this folder right after the change (drops images excluded from OCR, adds newly allowed files)",
        "Synchroniser ce dossier juste après la modification (retire les images exclues de l'OCR, ajoute les fichiers désormais autorisés)",
    ),
    (
        "roots remove",
        "Remove a registered folder from the index, with its documents and options (also works if the folder no longer exists on disk)",
        "Retirer un dossier enregistré de l'index, avec ses documents et ses options (fonctionne aussi si le dossier n'existe plus sur le disque)",
    ),
    (
        "roots remove:dir",
        "Path of the registered folder to remove",
        "Chemin du dossier enregistré à retirer",
    ),
    (
        "roots reconcile",
        "Sync one folder, or all registered folders that exist, with the files added, changed or deleted on disk",
        "Synchroniser un dossier, ou tous les dossiers enregistrés présents, avec les fichiers ajoutés, modifiés ou supprimés sur le disque",
    ),
    (
        "roots reconcile:dir",
        "Registered folder to sync (default: all of them)",
        "Dossier enregistré à synchroniser (par défaut : tous)",
    ),
    (
        "roots rebuild",
        "Rebuild all registered folders from scratch and keep their options (after an upgrade changes the index version, or if the index is damaged). Offline folders stay registered, and interrupting the rebuild keeps the previous setup",
        "Reconstruire tous les dossiers enregistrés à partir de zéro en gardant leurs options (si une mise à jour change la version de l'index, ou si l'index est endommagé). Les dossiers hors ligne restent enregistrés, et une interruption conserve la configuration précédente",
    ),
    (
        "rules show",
        "Show the current index rules",
        "Afficher les règles d'indexation actuelles",
    ),
    (
        "rules set",
        "Change the index rules (rebuild the index for them to take full effect). Only the options you pass are changed, and lists are replaced as a whole",
        "Modifier les règles d'indexation (reconstruisez l'index pour qu'elles s'appliquent entièrement). Seules les options indiquées changent, et les listes sont remplacées en entier",
    ),
    (
        "rules set:exclude",
        "Folder names to exclude (comma-separated), replaces the current list",
        "Noms de dossiers à exclure (séparés par des virgules), remplace la liste actuelle",
    ),
    (
        "rules set:exclude_ext",
        "Extensions to exclude (comma-separated, no dot, e.g. csv,tsv,log), replaces the current list",
        "Extensions à exclure (séparées par des virgules, sans point, par exemple csv,tsv,log), remplace la liste actuelle",
    ),
    (
        "rules set:ignore_pattern",
        "Global ignore patterns (comma-separated, .gitignore syntax, e.g. *.min.js,Cargo.lock), replaces the current list",
        "Motifs à ignorer partout (séparés par des virgules, syntaxe .gitignore, par exemple *.min.js,Cargo.lock), remplace la liste actuelle",
    ),
    (
        "rules set:add_ext",
        "Extra text extensions (comma-separated, no dot), replaces the current list",
        "Extensions texte supplémentaires (séparées par des virgules, sans point), remplace la liste actuelle",
    ),
    (
        "rules set:max_file_mb",
        "Maximum file size (MB)",
        "Taille maximale par fichier (Mo)",
    ),
    (
        "rules set:max_text_file_mb",
        "Separate size limit for plain text, code and data files (MB, 0 to use the file size limit)",
        "Limite de taille propre aux fichiers texte, de code et de données (Mo, 0 pour suivre la limite par fichier)",
    ),
    (
        "rules set:head_only_text_kb",
        "How many KB to index at the start of oversized text, code and data files (default 32, 0 to skip those files)",
        "Nombre de Ko à indexer au début des fichiers texte, de code et de données trop volumineux (32 par défaut, 0 pour ignorer ces fichiers)",
    ),
    (
        "rules set:skip_cloud",
        "Whether to skip cloud files that are not downloaded (true/false)",
        "Ignorer les fichiers cloud non téléchargés (true/false)",
    ),
    (
        "rules set:respect_gitignore",
        "Whether to honor .gitignore (true/false, .dowseignore always applies)",
        "Respecter .gitignore (true/false, .dowseignore s'applique toujours)",
    ),
    (
        "rules preset",
        "Show or apply the built-in rule presets",
        "Voir ou appliquer les préréglages intégrés",
    ),
    (
        "rules export",
        "Export the current rules to a JSON preset you can share",
        "Exporter les règles actuelles vers un préréglage JSON à partager",
    ),
    (
        "rules export:file",
        "Path of the JSON file to write",
        "Chemin du fichier JSON à écrire",
    ),
    (
        "rules export:name",
        "Preset name (default: the file name)",
        "Nom du préréglage (par défaut : le nom du fichier)",
    ),
    (
        "rules export:description",
        "Preset description",
        "Description du préréglage",
    ),
    (
        "rules import",
        "Import rules from a JSON preset (or a plain rules.json)",
        "Importer des règles depuis un préréglage JSON (ou un simple rules.json)",
    ),
    (
        "rules import:file",
        "Path of the JSON file to import",
        "Chemin du fichier JSON à importer",
    ),
    (
        "rules import:merge",
        "Merge lists with the current rules instead of replacing everything",
        "Fusionner les listes avec les règles actuelles au lieu de tout remplacer",
    ),
    (
        "rules preset list",
        "List the built-in presets",
        "Lister les préréglages intégrés",
    ),
    (
        "rules preset show",
        "Show the full content of a built-in preset",
        "Afficher le contenu complet d'un préréglage intégré",
    ),
    (
        "rules preset show:name",
        "Preset name (e.g. code-workspace / docs-archive / hybrid / minimal-clean)",
        "Nom du préréglage (par exemple code-workspace / docs-archive / hybrid / minimal-clean)",
    ),
    (
        "rules preset apply",
        "Apply a built-in preset to the current index rules",
        "Appliquer un préréglage intégré aux règles d'indexation actuelles",
    ),
    (
        "rules preset apply:name",
        "Preset name (e.g. code-workspace / docs-archive / hybrid / minimal-clean)",
        "Nom du préréglage (par exemple code-workspace / docs-archive / hybrid / minimal-clean)",
    ),
    (
        "rules preset apply:merge",
        "Merge lists with the current rules instead of replacing everything",
        "Fusionner les listes avec les règles actuelles au lieu de tout remplacer",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    fn args(list: &[&str]) -> impl Iterator<Item = OsString> {
        list.iter()
            .map(OsString::from)
            .collect::<Vec<_>>()
            .into_iter()
    }

    #[test]
    fn explicit_flag_wins_over_environment() {
        assert_eq!(
            resolve(args(&["status", "--lang", "fr"]), Some("en")),
            Lang::Fr
        );
        assert_eq!(
            resolve(args(&["--lang=zh", "status"]), Some("en")),
            Lang::Zh
        );
        assert_eq!(resolve(args(&["status"]), Some("fr-FR")), Lang::Fr);
        assert_eq!(
            resolve(args(&["search", "--", "--lang", "fr"]), Some("en")),
            Lang::En
        );
    }

    /// 收集整棵命令树里需要翻译的路径。
    fn collect(cmd: &Command, path: &str, out: &mut Vec<String>) {
        out.push(path.to_string());
        out.extend(
            cmd.get_arguments()
                .map(|a| format!("{path}:{}", a.get_id())),
        );
        for sub in cmd.get_subcommands() {
            collect(sub, format!("{path} {}", sub.get_name()).trim_start(), out);
        }
    }

    #[test]
    fn every_command_and_argument_is_translated_exactly_once() {
        let mut expected = Vec::new();
        collect(&crate::Cli::command(), "", &mut expected);
        let mut registered: Vec<String> = HELP.iter().map(|(k, ..)| k.to_string()).collect();
        expected.sort();
        registered.sort();
        assert_eq!(registered, expected);
    }

    #[test]
    fn localized_help_has_no_chinese_left() {
        fn check(cmd: &mut Command) {
            for text in [cmd.render_help(), cmd.render_long_help()] {
                let text = text.to_string();
                assert!(
                    !text.chars().any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c)),
                    "{text}"
                );
            }
            cmd.get_subcommands_mut().for_each(check);
        }
        for lang in [Lang::En, Lang::Fr] {
            let mut cmd = localize(crate::Cli::command(), lang);
            cmd.build();
            check(&mut cmd);
        }
    }

    #[test]
    fn localized_commands_still_parse() {
        for lang in [Lang::Zh, Lang::En, Lang::Fr] {
            let cmd = localize(crate::Cli::command(), lang);
            cmd.clone().debug_assert();
            let matches = cmd
                .try_get_matches_from([
                    "dowse", "roots", "set", "x", "--ocr", "false", "--lang", "fr",
                ])
                .unwrap();
            assert_eq!(matches.subcommand_name(), Some("roots"));
        }
    }
}
