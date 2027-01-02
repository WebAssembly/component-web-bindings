fn main() {
    let document = webp2::global_document();
    let body = document.body().unwrap();

    let heading = document.create_element("h1").unwrap();
    heading.set_class_name("hello");
    heading.set_text_content(Some("Hello from Rust!")).unwrap();

    body.append_child(&heading).unwrap();
}
