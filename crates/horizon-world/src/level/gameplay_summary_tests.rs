use super::*;

fn rows(text: &str) -> io::Result<Vec<Arc<Summary>>> {
    let dir = std::env::temp_dir().join(format!("horizon-gameplay-summary-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(format!("{:x}.json", text.len() * 31 + text.bytes().map(usize::from).sum::<usize>()));
    std::fs::write(&path, text).unwrap();
    let rows = read(&path);
    let _ = std::fs::remove_file(path);
    rows
}

#[test]
fn a_row_is_read_as_the_value_tree_read_it() {
    let rows = rows(
        r#"{"x":1,"states":[
        {"id":0,"replaceable":true,"can_occlude":true,"emission":7,"dampening":15,"hardness":1.5,
         "push":"DESTROY","outline":[[0.0,0.0,0.0,1.0,1.0,1.0]],
         "sound":{"volume":0.5,"pitch":2.0,"break":{"id":"a:b"},"place":{"id":"a:p"},"fall":{"id":"a:f"},"step":{"id":"a:s"}}},
        {"id":1}]}"#,
    )
    .unwrap();
    assert_eq!(rows.len(), 2);
    let first = &rows[0];
    assert!(first.flag("replaceable") && first.flag("can_occlude") && !first.flag("liquid"));
    assert_eq!((first.unsigned("emission"), first.unsigned("dampening")), (7, 15));
    assert_eq!(first.number("hardness"), 1.5);
    assert_eq!(first.text("push"), "DESTROY");
    assert_eq!((first.sound_number("volume"), first.sound_number("pitch")), (0.5, 2.0));
    assert_eq!(
        (first.sound_id("break"), first.sound_id("place"), first.sound_id("fall")),
        ("a:b", "a:p", "a:f")
    );
    // A row without columns reads as the value tree's defaults.
    let blank = &rows[1];
    assert!(!blank.flag("replaceable"));
    assert_eq!(blank.text("push"), "");
    assert_eq!((blank.sound_number("volume"), blank.sound_number("pitch")), (1.0, 1.0));
    assert_eq!(blank.sound_id("break"), "");
}

#[test]
fn a_like_row_is_the_row_it_names() {
    let rows = rows(
        r#"{"states":[{"id":0,"hardness":2.0,"push":"BLOCK"},{"id":1,"like":0},{"id":2,"hardness":3.0},{"id":3,"like":2},{"id":4,"like":0}]}"#,
    )
    .unwrap();
    let hardness: Vec<f64> = rows.iter().map(|row| row.number("hardness")).collect();
    assert_eq!(hardness, [2.0, 2.0, 3.0, 3.0, 2.0]);
    assert!(Arc::ptr_eq(&rows[0], &rows[1]) && Arc::ptr_eq(&rows[0], &rows[4]));
    assert_eq!(rows[4].text("push"), "BLOCK");
}

#[test]
fn a_like_row_must_name_an_earlier_row() {
    for text in [
        r#"{"states":[{"id":0,"like":0}]}"#,
        r#"{"states":[{"id":0},{"id":1,"like":2},{"id":2}]}"#,
    ] {
        let error = rows(text).unwrap_err().to_string();
        assert!(error.contains("does not come before it"), "{error}");
    }
}

#[test]
fn a_file_without_states_is_refused() {
    assert!(rows(r#"{"x":[]}"#).unwrap_err().to_string().contains("missing gameplay states"));
    assert!(rows(r#"{"states":null}"#).unwrap_err().to_string().contains("missing gameplay states"));
}
