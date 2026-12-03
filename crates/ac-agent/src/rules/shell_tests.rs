use super::*;

fn argvs(p: &Parsed) -> Vec<Vec<String>> {
    p.commands
        .iter()
        .map(|c| c.words.iter().map(|w| w.text.clone()).collect())
        .collect()
}

fn one(line: &str) -> Simple {
    let p = parse(line);
    assert!(p.unsupported.is_none(), "{line}: {:?}", p.unsupported);
    assert_eq!(p.commands.len(), 1, "{line}: {:?}", p.commands);
    p.commands[0].clone()
}

#[test]
fn quoting_and_escapes() {
    let p = parse(r#"git log --format='%h %s' "a b" c\ d \; e"#);
    assert_eq!(
        argvs(&p),
        [["git", "log", "--format=%h %s", "a b", "c d", ";", "e"]]
    );
    let p = parse("echo $'a\\tb' \"x\\\"y\" 'it''s'");
    assert_eq!(argvs(&p), [["echo", "a\tb", "x\"y", "its"]]);
    assert!(!p.commands[0].words.iter().any(|w| w.dynamic));
}

#[test]
fn separators_split_commands() {
    let p = parse("a 1; b 2 && c || d | e |& f & g\nh");
    let names: Vec<String> = argvs(&p).iter().map(|a| a[0].clone()).collect();
    assert_eq!(names, ["a", "b", "c", "d", "e", "f", "g", "h"]);
    // Quoted separators do not split.
    assert_eq!(argvs(&parse("echo 'a; b' \"c && d\"")).len(), 1);
}

#[test]
fn line_continuations_join() {
    assert_eq!(argvs(&parse("git \\\ndiff")), [["git", "diff"]]);
    assert_eq!(argvs(&parse("git di\\\nff")), [["git", "diff"]]);
}

#[test]
fn comments_are_dropped() {
    assert_eq!(argvs(&parse("ls # rm -rf ~")), [["ls"]]);
    assert_eq!(argvs(&parse("echo a#b")), [["echo", "a#b"]]);
}

#[test]
fn expansions_are_dynamic_and_substitutions_nested() {
    for line in [
        "echo $HOME",
        "echo ${x}",
        "echo \"$x\"",
        "echo $(id)",
        "echo `id`",
        "echo $((1+2))",
        "echo $[1+2]",
        "git diff --stat ${x:=\\$\\(touch\\ pwnA\\)}${x@P}",
        "ls ${y:=a\\[\\$\\(touch\\ pwnB\\)\\]}$[y]",
        "cat <(ls)",
        "echo $'\\x41'",
    ] {
        let p = parse(line);
        assert!(
            p.commands[0].words.iter().any(|w| w.dynamic),
            "{line}: {:?}",
            p.commands
        );
    }
    let p = parse("echo $(rm -rf x; ls `whoami`) <(cat a) >(tee b)");
    let nested: Vec<&str> = p.nested.iter().map(|c| c.words[0].text.as_str()).collect();
    for n in ["rm", "ls", "whoami", "cat", "tee"] {
        assert!(nested.contains(&n), "{n} in {nested:?}");
    }
    // A literal `$` and single-quoted text are not expansions.
    assert!(!one("echo '$(x)' a$ \\$y").words.iter().any(|w| w.dynamic));
}

#[test]
fn redirections() {
    for line in [
        "ls 2>&1",
        "ls >&2",
        "ls 1>&2 2>/dev/null",
        "ls > /dev/null",
        "ls &>/dev/null",
        "ls < input.txt",
        "ls 2>&-",
        "cat <<'EOF'\n$(x)\nEOF",
        "cat <<EOF\nplain\nEOF",
        "cat <<< hello",
    ] {
        assert_eq!(one(line).opaque, None, "{line}");
    }
    for line in [
        "ls > out",
        "ls >> out",
        "ls >| out",
        "ls &> out",
        "ls >&2'x'",
        "ls >& out",
        "ls <> f",
        "ls 2> err.log",
        "cat <<EOF\n$(touch x)\nEOF",
        "cat <<< \"$(id)\"",
        "ls > \"$f\"",
    ] {
        assert!(one(line).opaque.is_some(), "{line}");
    }
    // The here-document body is not a command.
    assert_eq!(
        argvs(&parse("cat <<EOF\nrm -rf /\nEOF\nls")),
        [["cat"], ["ls"]]
    );
}

#[test]
fn keywords_and_groups() {
    let p = parse("if git diff --quiet; then echo same; else rm x; fi");
    assert_eq!(
        argvs(&p),
        [
            vec!["git", "diff", "--quiet"],
            vec!["echo", "same"],
            vec!["rm", "x"]
        ]
    );
    let p = parse("(cd sub && make) ; { ls; }");
    assert_eq!(argvs(&p), [vec!["cd", "sub"], vec!["make"], vec!["ls"]]);
    let p = parse("for f in a b; do echo $f; done");
    assert!(p.unsupported.is_none());
    assert_eq!(argvs(&p), [["echo", "$f"]]);
}

#[test]
fn assignments_and_globs() {
    let c = one("FOO=1 BAR+=x git diff");
    assert!(c.words[0].assign && c.words[1].assign && !c.words[2].assign);
    assert!(!one("git --x=1").words[1].assign);
    assert!(one("a[i]=1").words[0].subscript);
    let c = one("ls *.rs src/*.rs a? {x,y}b [ab]c '*'");
    let g: Vec<(bool, bool)> = c.words.iter().map(|w| (w.glob, w.glob_first)).collect();
    assert_eq!(
        g,
        [
            (false, false),
            (true, true),
            (true, false),
            (true, false),
            (true, true),
            (true, true),
            (false, false)
        ]
    );
    // `{}` and `[` alone are not patterns.
    assert!(!one("find . -exec ls {} ;").words.iter().any(|w| w.glob));
    assert!(!one("[ -f x ]").words.iter().any(|w| w.glob));
}

#[test]
fn what_it_cannot_read_is_unsupported() {
    for line in [
        "case x in a) ls;; esac",
        "f() { ls; }",
        "function f { ls; }",
        "(( x = 1 ))",
        "echo 'unclosed",
        "echo \"unclosed",
        "echo $(unclosed",
        "cat <<EOF\nno end",
        "ls )",
        "coproc ls",
        "for ((i=0;i<3;i++)); do ls; done",
        "exec {fd}>out",
    ] {
        assert!(parse(line).unsupported.is_some(), "{line}");
    }
}

#[test]
fn deep_nesting_stops() {
    let line = format!("{}x{}", "$(".repeat(40), ")".repeat(40));
    assert!(parse(&line).unsupported.is_some());
}
