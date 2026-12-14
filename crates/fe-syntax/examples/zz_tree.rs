fn main() {
    let args: Vec<String> = std::env::args().collect();
    let lang = fe_syntax::language_by_name(&args[1]).unwrap();
    let text = args[2].replace("\\n", "\n");
    let tree = fe_syntax::parse_str(lang, &text, || false).unwrap();
    println!("{}", tree.root_node().to_sexp());
    fn walk(n: tree_sitter::Node, d: usize, t: &str) {
        println!(
            "{}{} {:?} {:?}",
            "  ".repeat(d),
            n.kind(),
            n.byte_range(),
            &t[n.byte_range()]
        );
        let mut c = n.walk();
        for ch in n.children(&mut c) {
            walk(ch, d + 1, t);
        }
    }
    walk(tree.root_node(), 0, &text);
}
