//! Faithful Rust port of GNU sed 4.10.
//!
//! `--help` and `--version` match GNU sed 4.10. In-place editing (`-i`)
//! is implemented with a checked metadata query: if inspecting the open
//! input file fails, the edit stops and the original file is left unchanged.
//! Other invocations are still a stub and exit 2.

use std::ffi::{OsStr, OsString};
use std::fs::{self, File, Metadata, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};

fn version_text() -> &'static str {
    include_str!("version.txt")
}

fn help_text() -> &'static str {
    include_str!("help.txt")
}

fn main() {
    let args: Vec<OsString> = std::env::args_os().collect();
    let name = args
        .first()
        .and_then(|prog| Path::new(prog).file_name())
        .and_then(|s| s.to_str())
        .unwrap_or("sed");
    if let Some(text) = info_text(&args) {
        let mut stdout = io::stdout();
        if let Err(e) = stdout
            .write_all(text.as_bytes())
            .and_then(|()| stdout.flush())
        {
            eprintln!("{name}: couldn't flush stdout: {}", io_message(&e));
            std::process::exit(4);
        }
        return;
    }
    if let Some(code) = run_in_place_if_requested(&args, name) {
        std::process::exit(code);
    }
    // Not yet a full implementation. Exit 2 so the official suite records a
    // failure rather than a false pass.
    if args.len() > 1 {
        eprintln!("{name}: Try '{name} --help' for more information.");
        std::process::exit(2);
    }
    std::process::exit(2);
}

/// The text for `--help` or `--version`, unless that word is a file name after
/// `--` or the argument of another option.
fn info_text(args: &[OsString]) -> Option<&'static str> {
    let mut args = args.iter().skip(1);
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--help") => return Some(help_text()),
            Some("--version") => return Some(version_text()),
            Some("--") => return None,
            Some("-e" | "--expression" | "-f" | "--file" | "-l" | "--line-length") => {
                args.next();
            }
            _ => {}
        }
    }
    None
}

/// Metadata lookup for an already opened input file.
///
/// Production uses `File::metadata`, which calls fstat on that descriptor.
/// Tests inject a failure so a later file cannot reuse an earlier file's metadata.
trait InputMetadata {
    fn metadata_of(&mut self, file: &File) -> io::Result<Metadata>;
    fn sync_replacement(&mut self, file: &File) -> io::Result<()>;
    fn sync_directory(&mut self, dir: &Path) -> io::Result<()>;
    fn rename_path(&mut self, from: &Path, to: &Path) -> io::Result<()>;
}

struct RealInputMetadata;

impl InputMetadata for RealInputMetadata {
    fn metadata_of(&mut self, file: &File) -> io::Result<Metadata> {
        file.metadata()
    }

    fn sync_replacement(&mut self, file: &File) -> io::Result<()> {
        file.sync_all()
    }

    fn sync_directory(&mut self, dir: &Path) -> io::Result<()> {
        let dir_file = File::open(dir)?;
        dir_file.sync_all()
    }

    fn rename_path(&mut self, from: &Path, to: &Path) -> io::Result<()> {
        fs::rename(from, to)
    }
}

#[derive(Debug)]
struct InPlaceRequest {
    quiet: bool,
    suffix: Option<OsString>,
    scripts: Vec<String>,
    files: Vec<OsString>,
}

fn run_in_place_if_requested(args: &[OsString], name: &str) -> Option<i32> {
    let parsed = match parse_in_place(args) {
        Ok(None) => return None,
        Ok(Some(req)) => req,
        Err(msg) => {
            eprintln!("{name}: {msg}");
            return Some(1);
        }
    };
    Some(execute_in_place(&parsed, name, &mut RealInputMetadata))
}

fn script_text(arg: &OsStr) -> Result<String, String> {
    match arg.to_str() {
        Some(script) => Ok(script.to_string()),
        None => Err("scripts that are not valid UTF-8 are not supported yet".to_string()),
    }
}

fn parse_in_place(args: &[OsString]) -> Result<Option<InPlaceRequest>, String> {
    let mut quiet = false;
    let mut suffix: Option<OsString> = None;
    let mut in_place = false;
    let mut scripts: Vec<String> = Vec::new();
    let mut files: Vec<OsString> = Vec::new();
    let mut saw_script_option = false;
    let mut end_opts = false;
    let mut i = 1;
    while i < args.len() {
        let arg = &args[i];
        if end_opts || !arg.as_encoded_bytes().starts_with(b"-") || arg == "-" {
            files.push(arg.clone());
            i += 1;
            continue;
        }
        let Some(arg) = arg.to_str() else {
            return Err("options that are not valid UTF-8 are not supported yet".to_string());
        };
        if arg == "--" {
            end_opts = true;
            i += 1;
            continue;
        }
        if arg == "-n" || arg == "--quiet" || arg == "--silent" {
            quiet = true;
            i += 1;
            continue;
        }
        if arg == "-e" || arg == "--expression" {
            i += 1;
            let Some(script) = args.get(i) else {
                return Err("option requires an argument -- 'e'".to_string());
            };
            scripts.push(script_text(script)?);
            saw_script_option = true;
            i += 1;
            continue;
        }
        if let Some(script) = arg.strip_prefix("--expression=") {
            scripts.push(script.to_string());
            saw_script_option = true;
            i += 1;
            continue;
        }
        if let Some(script) = arg.strip_prefix("-e") {
            scripts.push(script.to_string());
            saw_script_option = true;
            i += 1;
            continue;
        }
        if arg == "--in-place" {
            in_place = true;
            suffix = Some(OsString::new());
            i += 1;
            continue;
        }
        if let Some(rest) = arg.strip_prefix("--in-place=") {
            in_place = true;
            suffix = Some(OsString::from(rest));
            i += 1;
            continue;
        }
        if let Some(cluster) = arg.strip_prefix('-')
            && !cluster.starts_with('-')
            && cluster.contains('i')
        {
            let (before, after) = cluster.split_once('i').unwrap_or((cluster, ""));
            if before.chars().all(|c| c == 'n') {
                if before.contains('n') {
                    quiet = true;
                }
                in_place = true;
                suffix = Some(OsString::from(after));
                i += 1;
                continue;
            }
        }
        // Unknown option: if this invocation is not in-place, leave the stub path alone.
        // If we already saw -i, treat it as an error.
        if in_place {
            return Err(format!("invalid option -- '{arg}'"));
        }
        return Ok(None);
    }
    if !in_place {
        return Ok(None);
    }
    // Without -e, the first argument that is not an option is the script.
    if !saw_script_option {
        if files.is_empty() {
            return Err("missing script".to_string());
        }
        scripts.push(script_text(&files.remove(0))?);
    }
    if let Some(suffix) = suffix.as_ref().and_then(|s| s.to_str())
        && suffix.contains(['*', '/'])
    {
        return Err(format!("unsupported backup suffix '{suffix}'"));
    }
    Ok(Some(InPlaceRequest {
        quiet,
        suffix,
        scripts,
        files,
    }))
}

fn execute_in_place(req: &InPlaceRequest, name: &str, meta: &mut dyn InputMetadata) -> i32 {
    if req.files.is_empty() {
        eprintln!("{name}: no input files");
        return 4;
    }
    // One -e at a time: an `s` command cannot go on in the next one.
    let parsed: Result<Vec<_>, _> = req.scripts.iter().map(|s| parse_program(s)).collect();
    let program = match parsed.map(|parts| parts.concat()) {
        Ok(p) => p,
        Err(msg) => {
            eprintln!("{name}: {msg}");
            return 1;
        }
    };
    let mut status = 0;
    for file in &req.files {
        let path = PathBuf::from(file);
        match edit_one_file(&path, &program, req.quiet, req.suffix.as_ref(), meta) {
            Ok(false) => {}
            // q ends the whole run: later files stay as they are.
            Ok(true) => break,
            Err(err) => {
                eprintln!("{name}: {err}");
                status = err.exit_code();
                if err.stop_all() {
                    break;
                }
            }
        }
    }
    status
}

#[derive(Debug)]
struct EditError {
    message: String,
    code: i32,
    stop: bool,
}

impl EditError {
    fn new(message: String, code: i32, stop: bool) -> Self {
        Self {
            message,
            code,
            stop,
        }
    }

    fn exit_code(&self) -> i32 {
        self.code
    }

    fn stop_all(&self) -> bool {
        self.stop
    }
}

impl std::fmt::Display for EditError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

/// Returns whether the program quit.
fn edit_one_file(
    path: &Path,
    program: &[Command],
    quiet: bool,
    suffix: Option<&OsString>,
    meta_src: &mut dyn InputMetadata,
) -> Result<bool, EditError> {
    let mut input = File::open(path).map_err(|e| {
        EditError::new(
            format!("can't read {}: {}", path.display(), io_message(&e)),
            2,
            false,
        )
    })?;
    // Check fstat on this descriptor. Do not keep metadata from a previous file.
    let meta = meta_src.metadata_of(&input).map_err(|e| {
        EditError::new(
            format!(
                "failed to inspect {}: {}; in-place edit aborted",
                path.display(),
                io_message(&e)
            ),
            4,
            true,
        )
    })?;
    if !meta.file_type().is_file() {
        return Err(EditError::new(
            format!("couldn't edit {}: not a regular file", path.display()),
            4,
            true,
        ));
    }
    let mut data = Vec::new();
    input.read_to_end(&mut data).map_err(|e| {
        EditError::new(
            format!("read error on {}: {}", path.display(), io_message(&e)),
            4,
            true,
        )
    })?;
    let (output, quit) =
        apply_program(program, &data, quiet).map_err(|msg| EditError::new(msg, 1, true))?;

    let dir = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let tmp = unique_temp_path(dir, path);
    let write_result = write_replacement(&tmp, &output, &meta, meta_src);
    if let Err(e) = write_result {
        let _ = fs::remove_file(&tmp);
        return Err(EditError::new(
            format!(
                "couldn't write replacement for {}: {}",
                path.display(),
                io_message(&e)
            ),
            4,
            true,
        ));
    }

    // Sync the directory that will hold the rename before the rename commits.
    if let Err(e) = meta_src.sync_directory(dir) {
        let _ = fs::remove_file(&tmp);
        return Err(EditError::new(
            format!(
                "couldn't sync directory for {}: {}; original left unchanged",
                path.display(),
                io_message(&e)
            ),
            4,
            true,
        ));
    }

    let mut backup_path: Option<PathBuf> = None;
    if let Some(suf) = suffix
        && !suf.is_empty()
    {
        let mut backup = path.as_os_str().to_os_string();
        backup.push(suf);
        let backup = PathBuf::from(backup);
        if let Err(e) = meta_src.rename_path(path, &backup) {
            let _ = fs::remove_file(&tmp);
            return Err(EditError::new(
                format!(
                    "couldn't create backup for {}: {}",
                    path.display(),
                    io_message(&e)
                ),
                4,
                true,
            ));
        }
        backup_path = Some(backup);
    }

    if let Err(e) = meta_src.rename_path(&tmp, path) {
        let _ = fs::remove_file(&tmp);
        if let Some(backup) = backup_path {
            let _ = fs::rename(&backup, path);
        }
        return Err(EditError::new(
            format!(
                "couldn't rename replacement for {}: {}",
                path.display(),
                io_message(&e)
            ),
            4,
            true,
        ));
    }
    Ok(quit)
}

fn write_replacement(
    tmp: &Path,
    output: &[u8],
    meta: &Metadata,
    sync: &mut dyn InputMetadata,
) -> io::Result<()> {
    let mut file = OpenOptions::new().write(true).create_new(true).open(tmp)?;
    file.write_all(output)?;
    file.flush()?;
    let mode = meta.mode() & 0o7777;
    fs::set_permissions(tmp, fs::Permissions::from_mode(mode))?;
    // Preserve owner when the process is allowed to. A failure here is not a
    // metadata-query failure; the mode still comes from this file's own fstat.
    let _ = std::os::unix::fs::chown(tmp, Some(meta.uid()), Some(meta.gid()));
    // Flush the replacement to stable storage before it is renamed into place.
    sync.sync_replacement(&file)?;
    Ok(())
}

fn unique_temp_path(dir: &Path, path: &Path) -> PathBuf {
    let base = path
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "sed".to_string());
    let pid = std::process::id();
    for n in 0..1000 {
        let candidate = dir.join(format!(".{base}.sed-rs-{pid}-{n}"));
        if !candidate.exists() {
            return candidate;
        }
    }
    dir.join(format!(".{base}.sed-rs-{pid}-x"))
}

fn io_message(err: &io::Error) -> String {
    let raw = err.to_string();
    // std adds " (os error N)"; GNU prints the strerror text only.
    if let Some(idx) = raw.find(" (os error ") {
        raw[..idx].to_string()
    } else {
        raw
    }
}

#[derive(Debug, Clone)]
enum Address {
    All,
    Line(usize),
    Last,
}

#[derive(Debug, Clone)]
enum Command {
    Print(Address),
    Delete(Address),
    LineNumber(Address),
    Quit(Address),
    Substitute {
        address: Address,
        pattern: Vec<u8>,
        replacement: Vec<u8>,
        global: bool,
        print: bool,
    },
}

fn parse_program(script: &str) -> Result<Vec<Command>, String> {
    let bytes = script.as_bytes();
    let mut i = 0;
    let mut cmds = Vec::new();
    while i < bytes.len() {
        while i < bytes.len()
            && (bytes[i] == b';' || bytes[i] == b'\n' || bytes[i] == b' ' || bytes[i] == b'\t')
        {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let address = parse_address(bytes, &mut i)?;
        if matches!(address, Address::Line(0)) {
            return Err("invalid usage of line address 0".to_string());
        }
        while i < bytes.len() && (bytes[i] == b' ' || bytes[i] == b'\t') {
            i += 1;
        }
        if i >= bytes.len() {
            return Err("missing command".to_string());
        }
        let cmd = bytes[i];
        i += 1;
        match cmd {
            b'p' => cmds.push(Command::Print(address)),
            b'd' => cmds.push(Command::Delete(address)),
            b'=' => cmds.push(Command::LineNumber(address)),
            b'q' => cmds.push(Command::Quit(address)),
            b's' => cmds.push(parse_substitute(bytes, &mut i, address)?),
            other => {
                return Err(format!("unsupported command '{}'", other as char));
            }
        }
        while i < bytes.len() && (bytes[i] == b' ' || bytes[i] == b'\t') {
            i += 1;
        }
        if i < bytes.len() && bytes[i] != b';' && bytes[i] != b'\n' {
            return Err("extra characters after command".to_string());
        }
    }
    Ok(cmds)
}

fn parse_address(bytes: &[u8], i: &mut usize) -> Result<Address, String> {
    if *i >= bytes.len() {
        return Ok(Address::All);
    }
    if bytes[*i] == b'$' {
        *i += 1;
        return Ok(Address::Last);
    }
    if bytes[*i].is_ascii_digit() {
        let start = *i;
        while *i < bytes.len() && bytes[*i].is_ascii_digit() {
            *i += 1;
        }
        let text = std::str::from_utf8(&bytes[start..*i]).unwrap_or("0");
        let n: usize = text.parse().map_err(|_| "invalid address".to_string())?;
        return Ok(Address::Line(n));
    }
    Ok(Address::All)
}

fn parse_substitute(bytes: &[u8], i: &mut usize, address: Address) -> Result<Command, String> {
    if *i >= bytes.len() {
        return Err("unterminated 's' command".to_string());
    }
    let delim = bytes[*i];
    *i += 1;
    // Matching is literal so far. Refuse what needs a regular expression, so
    // -i does not report success for an edit it did not make.
    let pattern = read_until_delim(bytes, i, delim, b".*[^$", b"+?|(){}<>'`")?;
    let replacement = read_until_delim(bytes, i, delim, b"", b"&")?;
    if delim == b'&' && replacement.contains(&b'&') {
        return Err("unsupported escape '\\&' in 's'".to_string());
    }
    let mut global = false;
    let mut print = false;
    while *i < bytes.len() {
        match bytes[*i] {
            b'g' if !global => global = true,
            b'p' if !print => print = true,
            flag @ (b'g' | b'p') => {
                return Err(format!(
                    "multiple '{}' options to 's' command",
                    flag as char
                ));
            }
            b';' | b'\n' => break,
            b' ' | b'\t' => {}
            other => return Err(format!("unknown option to 's': {}", other as char)),
        }
        *i += 1;
    }
    if pattern.is_empty() {
        return Err("empty regular expression".to_string());
    }
    Ok(Command::Substitute {
        address,
        pattern,
        replacement,
        global,
        print,
    })
}

/// Read up to `delim`. A plain byte in `special`, an escaped byte in `escapes`,
/// and an escaped letter or digit have a meaning this port does not support yet.
/// As the delimiter, a `special` byte keeps that meaning even when it is escaped.
fn read_until_delim(
    bytes: &[u8],
    i: &mut usize,
    delim: u8,
    special: &[u8],
    escapes: &[u8],
) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    while *i < bytes.len() {
        let b = bytes[*i];
        *i += 1;
        if b == b'\n' {
            break;
        }
        if b == delim {
            return Ok(out);
        }
        if b == b'\\' {
            if *i >= bytes.len() {
                return Err("unterminated 's' command".to_string());
            }
            let next = bytes[*i];
            *i += 1;
            if next == delim && !special.contains(&next) {
                out.push(delim);
            } else if next == delim
                || (next.is_ascii_alphanumeric() && next != b'n')
                || escapes.contains(&next)
            {
                return Err(format!("unsupported escape '\\{}' in 's'", next as char));
            } else if next == b'n' {
                out.push(b'\n');
            } else {
                out.push(next);
            }
            continue;
        }
        if special.contains(&b) {
            return Err(format!(
                "unsupported regular expression character '{}' in 's'",
                b as char
            ));
        }
        out.push(b);
    }
    Err("unterminated 's' command".to_string())
}

fn address_matches(address: &Address, line_no: usize, is_last: bool) -> bool {
    match address {
        Address::All => true,
        Address::Line(n) => *n == line_no,
        Address::Last => is_last,
    }
}

/// Yields each line without its newline, whether it had one, and whether it is
/// the last. Copying short lines up front would take over 30 times their size.
fn split_records(data: &[u8]) -> impl Iterator<Item = (&[u8], bool, bool)> {
    let mut seen = 0;
    data.split_inclusive(|b| *b == b'\n').map(move |record| {
        seen += record.len();
        let line = record.strip_suffix(b"\n");
        (line.unwrap_or(record), line.is_some(), seen == data.len())
    })
}

fn apply_program(program: &[Command], data: &[u8], quiet: bool) -> Result<(Vec<u8>, bool), String> {
    let lines = split_records(data);
    let mut out = Vec::new();
    let mut quit = false;
    // The last line had no newline. GNU adds it only when more output follows.
    let mut missing_newline = false;
    let mut print_line = |out: &mut Vec<u8>, line: &[u8], newline: bool| {
        if missing_newline {
            out.push(b'\n');
        }
        out.extend_from_slice(line);
        if newline {
            out.push(b'\n');
        }
        missing_newline = !newline;
    };
    for (idx, (line, had_nl, is_last)) in lines.enumerate() {
        if quit {
            break;
        }
        let line_no = idx + 1;
        let mut pattern = line.to_vec();
        let mut deleted = false;
        for cmd in program {
            match cmd {
                Command::Print(addr) => {
                    if address_matches(addr, line_no, is_last) {
                        print_line(&mut out, &pattern, had_nl);
                    }
                }
                Command::Delete(addr) => {
                    if address_matches(addr, line_no, is_last) {
                        deleted = true;
                        break;
                    }
                }
                Command::LineNumber(addr) => {
                    if address_matches(addr, line_no, is_last) {
                        print_line(&mut out, line_no.to_string().as_bytes(), true);
                    }
                }
                Command::Quit(addr) => {
                    if address_matches(addr, line_no, is_last) {
                        quit = true;
                        break;
                    }
                }
                Command::Substitute {
                    address,
                    pattern: pat,
                    replacement,
                    global,
                    print,
                } => {
                    if address_matches(address, line_no, is_last) {
                        let replaced;
                        (pattern, replaced) = substitute(&pattern, pat, replacement, *global);
                        if *print && replaced {
                            print_line(&mut out, &pattern, had_nl);
                        }
                    }
                }
            }
        }
        if !deleted && !quiet {
            print_line(&mut out, &pattern, had_nl);
        }
        if quit {
            break;
        }
    }
    // Unlike reaching the end of the input, q adds a missing final newline.
    if quit && missing_newline {
        out.push(b'\n');
    }
    Ok((out, quit))
}

fn substitute(line: &[u8], pattern: &[u8], replacement: &[u8], global: bool) -> (Vec<u8>, bool) {
    if pattern.is_empty() {
        return (line.to_vec(), false);
    }
    let mut out = Vec::new();
    let mut i = 0;
    let mut replaced = false;
    while i < line.len() {
        if (!replaced || global) && line[i..].starts_with(pattern) {
            append_replacement(&mut out, replacement, pattern);
            i += pattern.len();
            replaced = true;
            continue;
        }
        out.push(line[i]);
        i += 1;
    }
    (out, replaced)
}

fn append_replacement(out: &mut Vec<u8>, replacement: &[u8], matched: &[u8]) {
    for &b in replacement {
        if b == b'&' {
            out.extend_from_slice(matched);
        } else {
            out.push(b);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::PermissionsExt;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT: AtomicU64 = AtomicU64::new(0);

    #[test]
    fn version_matches_sed_4_10() {
        let text = version_text();
        assert!(text.contains("sed (GNU sed) 4.10"));
        assert!(text.contains("bug-sed@gnu.org"));
    }

    #[test]
    fn help_lists_expected_flags_and_bug_address() {
        let body = help_text();
        assert!(body.contains("--in-place"));
        assert!(body.contains("bug-sed@gnu.org"));
    }

    fn edit(script: &str, data: &[u8]) -> Result<Vec<u8>, String> {
        apply_program(&parse_program(script)?, data, false).map(|(out, _)| out)
    }

    #[test]
    fn unsupported_scripts_are_refused() {
        for script in [
            "s/a.b/X/",
            "s/^/> /",
            "s/$/!/",
            "s/a*/X/",
            "s/[ab]/X/",
            "s/\\(a\\)/X/",
            "s/a/\\1/",
            "s/a/\\&/",
            "s/a/\\t/",
            "dp",
            "p p",
            "q5",
            "0d",
        ] {
            assert!(parse_program(script).is_err(), "{script}");
        }
        let args = |suffix: &str| ["sed", suffix, "p", "f"].map(OsString::from);
        assert!(parse_in_place(&args("-ibak_*")).is_err());
        assert!(parse_in_place(&args("-i.bak")).is_ok());
    }

    #[test]
    fn substitutions_that_gnu_sed_reads_differently_are_refused() {
        for script in [
            "s/a/b/gg",
            "s/a/b/pgp",
            "s/a\nb/X/",
            "s/a/b\nc/",
            "s\na\nb\n",
            "s.a\\.b.X.",
            "s*a\\*b*X*",
            "s&a&\\&&",
        ] {
            assert!(parse_program(script).is_err(), "{script}");
        }
        assert_eq!(edit("s/a/b/gp", b"aa\n").unwrap(), b"bb\nbb\n");
        assert_eq!(edit("s.a.x\\.y.", b"a\n").unwrap(), b"x.y\n");
        assert_eq!(edit("s&a\\&b&X&", b"a&b\n").unwrap(), b"X\n");
        assert_eq!(edit("s|a\\|b|X|", b"a|b\n").unwrap(), b"X\n");
    }

    #[test]
    fn a_command_does_not_go_on_in_the_next_expression() {
        let file = temp_dir().join("f");
        fs::write(&file, "1\n").unwrap();
        let req = InPlaceRequest {
            quiet: false,
            suffix: None,
            scripts: vec!["s/1/X\\".into(), "Y/".into()],
            files: vec![file.clone().into()],
        };
        assert_eq!(execute_in_place(&req, "sed", &mut RealInputMetadata), 1);
        assert_eq!(fs::read(&file).unwrap(), b"1\n");
    }

    #[test]
    fn literal_substitutions_still_work() {
        assert_eq!(edit("s/a\\.b/X/g", b"a.b axb a.b\n").unwrap(), b"X axb X\n");
        assert_eq!(
            edit("s,/,[&],p ; $d", b"a/b\nc\n").unwrap(),
            b"a[/]b\na[/]b\n"
        );
        assert_eq!(edit("s/b/x\\ny/", b"abc\n").unwrap(), b"ax\nyc\n");
        // An escaped punctuation byte stands for itself.
        assert_eq!(edit("s|a\\/b|X|", b"a/b\n").unwrap(), b"X\n");
        assert_eq!(edit("s/a\\-b/\\\"q\\\"/", b"a-b\n").unwrap(), b"\"q\"\n");
        assert_eq!(edit("s/a/x\\\ny/", b"a\n").unwrap(), b"x\ny\n");
    }

    #[test]
    fn lines_are_split_with_their_newline_and_last_flags() {
        let split = |data| split_records(data).collect::<Vec<_>>();
        assert_eq!(split(b""), []);
        assert_eq!(
            split(b"a\n\nb"),
            [
                (&b"a"[..], true, false),
                (b"", true, false),
                (b"b", false, true)
            ]
        );
        assert_eq!(split(b"\n"), [(&b""[..], true, true)]);
    }

    #[test]
    fn a_repeated_last_line_without_newline_is_separated() {
        assert_eq!(edit("p", b"a\nb").unwrap(), b"a\na\nb\nb");
        assert_eq!(edit("$=", b"a\nb").unwrap(), b"a\n2\nb");
    }

    #[test]
    fn quit_adds_a_missing_final_newline() {
        assert_eq!(edit("$q", b"a\nb").unwrap(), b"a\nb\n");
        assert_eq!(edit("$d;$q", b"a\nb").unwrap(), b"a\n");
    }

    #[test]
    fn quit_and_unusable_files_leave_later_files_alone() {
        let dir = temp_dir();
        let run = |script: &str, names: &[&str]| {
            fs::write(dir.join("a"), b"1\n2\n").unwrap();
            fs::write(dir.join("b"), b"1\n2\n").unwrap();
            let req = InPlaceRequest {
                quiet: false,
                suffix: None,
                scripts: vec![script.into()],
                files: names.iter().map(|n| dir.join(n).into()).collect(),
            };
            let code = execute_in_place(&req, "sed", &mut RealInputMetadata);
            let read = |n: &str| fs::read_to_string(dir.join(n)).unwrap();
            (code, read("a"), read("b"))
        };
        let text = |s: &str| s.to_string();
        assert_eq!(run("1q", &["a", "b"]), (0, text("1\n"), text("1\n2\n")));
        // "." is a directory, which ends the run; a missing file does not.
        assert_eq!(
            run("1d", &["a", ".", "b"]),
            (4, text("2\n"), text("1\n2\n"))
        );
        assert_eq!(run("1d", &["a", "no", "b"]), (2, text("2\n"), text("2\n")));
        assert_eq!(run("1d", &[]).0, 4);
        let _ = fs::remove_dir_all(&dir);
    }

    fn temp_dir() -> PathBuf {
        let n = NEXT.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!("sed-rs-inplace-{}-{n}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    struct FailOnCall {
        fail_on: usize,
        calls: usize,
    }

    impl InputMetadata for FailOnCall {
        fn metadata_of(&mut self, file: &File) -> io::Result<Metadata> {
            self.calls += 1;
            if self.calls == self.fail_on {
                return Err(io::Error::other("injected fstat failure"));
            }
            file.metadata()
        }

        fn sync_replacement(&mut self, file: &File) -> io::Result<()> {
            file.sync_all()
        }

        fn sync_directory(&mut self, dir: &Path) -> io::Result<()> {
            File::open(dir)?.sync_all()
        }

        fn rename_path(&mut self, from: &Path, to: &Path) -> io::Result<()> {
            fs::rename(from, to)
        }
    }

    struct SyncLog {
        events: Vec<&'static str>,
        fail_file: bool,
        fail_dir: bool,
    }

    impl InputMetadata for SyncLog {
        fn metadata_of(&mut self, file: &File) -> io::Result<Metadata> {
            file.metadata()
        }

        fn sync_replacement(&mut self, file: &File) -> io::Result<()> {
            self.events.push("sync_file");
            if self.fail_file {
                return Err(io::Error::other("injected file sync failure"));
            }
            file.sync_all()
        }

        fn sync_directory(&mut self, dir: &Path) -> io::Result<()> {
            self.events.push("sync_dir");
            if self.fail_dir {
                return Err(io::Error::other("injected directory sync failure"));
            }
            File::open(dir)?.sync_all()
        }

        fn rename_path(&mut self, from: &Path, to: &Path) -> io::Result<()> {
            self.events.push("rename");
            fs::rename(from, to)
        }
    }

    #[test]
    fn in_place_syncs_replacement_and_directory_before_rename() {
        let dir = temp_dir();
        let path = dir.join("durable.txt");
        fs::write(&path, b"before\n").unwrap();
        let req = InPlaceRequest {
            quiet: false,
            suffix: None,
            scripts: vec!["s/before/after/".to_string()],
            files: vec![path.clone().into_os_string()],
        };
        let mut log = SyncLog {
            events: Vec::new(),
            fail_file: false,
            fail_dir: false,
        };
        let code = execute_in_place(&req, "sed", &mut log);
        assert_eq!(code, 0);
        assert_eq!(fs::read(&path).unwrap(), b"after\n");
        let file_sync = log.events.iter().position(|e| *e == "sync_file");
        let dir_sync = log.events.iter().position(|e| *e == "sync_dir");
        let rename = log.events.iter().position(|e| *e == "rename");
        assert!(file_sync.is_some(), "replacement file was not synced");
        assert!(dir_sync.is_some(), "destination directory was not synced");
        assert!(rename.is_some(), "replacement was not renamed");
        assert!(file_sync < rename, "file sync must happen before rename");
        assert!(
            dir_sync < rename,
            "directory sync must happen before rename"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn file_sync_failure_leaves_original_unchanged() {
        let dir = temp_dir();
        let path = dir.join("keep.txt");
        fs::write(&path, b"original\n").unwrap();
        let req = InPlaceRequest {
            quiet: false,
            suffix: None,
            scripts: vec!["s/original/changed/".to_string()],
            files: vec![path.clone().into_os_string()],
        };
        let mut log = SyncLog {
            events: Vec::new(),
            fail_file: true,
            fail_dir: false,
        };
        let code = execute_in_place(&req, "sed", &mut log);
        assert_ne!(code, 0);
        assert_eq!(fs::read(&path).unwrap(), b"original\n");
        assert!(!log.events.contains(&"rename"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn directory_sync_failure_leaves_original_unchanged() {
        let dir = temp_dir();
        let path = dir.join("keep.txt");
        fs::write(&path, b"original\n").unwrap();
        let req = InPlaceRequest {
            quiet: false,
            suffix: None,
            scripts: vec!["s/original/changed/".to_string()],
            files: vec![path.clone().into_os_string()],
        };
        let mut log = SyncLog {
            events: Vec::new(),
            fail_file: false,
            fail_dir: true,
        };
        let code = execute_in_place(&req, "sed", &mut log);
        assert_ne!(code, 0);
        assert_eq!(fs::read(&path).unwrap(), b"original\n");
        assert!(!log.events.contains(&"rename"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn in_place_substitute_rewrites_file() {
        let dir = temp_dir();
        let path = dir.join("one.txt");
        fs::write(&path, b"foo\nbar\n").unwrap();
        let req = InPlaceRequest {
            quiet: false,
            suffix: None,
            scripts: vec!["s/foo/baz/".to_string()],
            files: vec![path.clone().into_os_string()],
        };
        let code = execute_in_place(&req, "sed", &mut RealInputMetadata);
        assert_eq!(code, 0);
        assert_eq!(fs::read(&path).unwrap(), b"baz\nbar\n");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn failed_metadata_on_later_file_aborts_and_leaves_that_file_unchanged() {
        let dir = temp_dir();
        let first = dir.join("first.txt");
        let second = dir.join("second.txt");
        fs::write(&first, b"alpha\n").unwrap();
        fs::write(&second, b"beta\n").unwrap();
        fs::set_permissions(&first, fs::Permissions::from_mode(0o600)).unwrap();
        fs::set_permissions(&second, fs::Permissions::from_mode(0o644)).unwrap();
        let before = fs::read(&second).unwrap();
        let mode_before = fs::metadata(&second).unwrap().permissions().mode() & 0o777;

        let req = InPlaceRequest {
            quiet: false,
            suffix: None,
            scripts: vec!["s/a/A/g".to_string()],
            files: vec![
                first.clone().into_os_string(),
                second.clone().into_os_string(),
            ],
        };
        let mut fault = FailOnCall {
            fail_on: 2,
            calls: 0,
        };
        let code = execute_in_place(&req, "sed", &mut fault);
        assert_ne!(code, 0);
        assert_eq!(fs::read(&second).unwrap(), before);
        let mode_after = fs::metadata(&second).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode_after, mode_before);
        // The first file was inspected successfully and may have been edited.
        assert_eq!(fs::read(&first).unwrap(), b"AlphA\n");
        let leftovers: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .filter(|n| n.to_string_lossy().contains("sed-rs-"))
            .collect();
        assert!(leftovers.is_empty(), "temporary replacement left behind");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn failed_metadata_on_first_file_does_not_rewrite_it() {
        let dir = temp_dir();
        let path = dir.join("only.txt");
        fs::write(&path, b"keep\n").unwrap();
        let req = InPlaceRequest {
            quiet: false,
            suffix: None,
            scripts: vec!["s/keep/gone/".to_string()],
            files: vec![path.clone().into_os_string()],
        };
        let mut fault = FailOnCall {
            fail_on: 1,
            calls: 0,
        };
        let code = execute_in_place(&req, "sed", &mut fault);
        assert_ne!(code, 0);
        assert_eq!(fs::read(&path).unwrap(), b"keep\n");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn parse_detects_in_place_and_ignores_other_invocations() {
        let args = vec!["sed".into(), "-i".into(), "s/a/b/".into(), "file".into()];
        let parsed = parse_in_place(&args).unwrap().unwrap();
        assert_eq!(parsed.scripts, vec!["s/a/b/".to_string()]);
        assert_eq!(parsed.files, vec![OsString::from("file")]);

        let stub = vec!["sed".into(), "s/foo/bar/".into()];
        assert!(parse_in_place(&stub).unwrap().is_none());
    }

    #[test]
    fn a_file_name_is_not_taken_for_the_script() {
        let parse = |args: &[&[u8]]| {
            let args = args.iter().map(|a| OsStr::from_bytes(a).to_os_string());
            parse_in_place(&args.collect::<Vec<_>>())
        };
        let before_e = parse(&[b"sed", b"-i", b"p", b"-e", b"d", b"f"])
            .unwrap()
            .unwrap();
        assert_eq!(before_e.scripts, ["d"]);
        assert_eq!(before_e.files, ["p", "f"]);

        let name = b"caf\xe9";
        let latin1 = parse(&[b"sed", b"-i", b"p", name]).unwrap().unwrap();
        assert_eq!(latin1.files, [OsStr::from_bytes(name)]);
        assert!(parse(&[b"sed", b"-i", b"s/\xe9/e/", b"f"]).is_err());
        assert!(parse(&[b"sed", b"-i", b"-e", b"\xe9", b"f"]).is_err());
        assert!(parse(&[b"sed", b"-i\xe9", b"p", b"f"]).is_err());
        assert!(parse(&[b"sed", b"-i"]).is_err());
    }

    #[test]
    fn help_is_only_an_option_where_an_option_can_be() {
        let info = |args: &[&str]| info_text(&args.iter().map(OsString::from).collect::<Vec<_>>());
        assert_eq!(info(&["sed", "-i", "--help"]), Some(help_text()));
        assert_eq!(info(&["sed", "--version", "--help"]), Some(version_text()));
        assert_eq!(info(&["sed", "-i", "p", "--", "--help"]), None);
        assert_eq!(info(&["sed", "-e", "--version", "f"]), None);
    }
}
