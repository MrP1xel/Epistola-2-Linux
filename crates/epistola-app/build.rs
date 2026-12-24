fn main() {
    glib_build_tools::compile_resources(&["../../data", "../../docs"], "../../data/epistola.gresource.xml", "epistola.gresource");
}
