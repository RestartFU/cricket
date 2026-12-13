use anyhow::Result;
use cricket::{
    protocol::*,
    ui::{Element, Form, Scoreboard, Title},
};

#[test]
fn scoreboard_and_title() -> Result<()> {
    let mut board = Scoreboard::new("Example");
    board.append("a\nb")?;
    let old = board.clone();
    board.remove(0);
    let packets = board.packets(Some(&old))?;
    let clear = packets[0].parse::<SetScore>()?;
    assert_eq!(clear.entries.len(), 2);
    assert_eq!(clear.entries[0].identity_type, 0);
    let lines = packets[1].parse::<SetScore>()?;
    assert_eq!(lines.entries[0].display_name, " b    ");
    let title = Title::new("ready").packets()?;
    assert_eq!(title[0].parse::<SetTitle>()?.remain_duration, 40);
    Ok(())
}

#[test]
fn form_validation() -> Result<()> {
    let form = Form::Custom {
        title: "Options".into(),
        content: vec![
            Element::Toggle {
                text: "sound".into(),
                default: false,
            },
            Element::Slider {
                text: "scale".into(),
                min: 1.,
                max: 10.,
                step: 1.,
                default: 1.,
            },
        ],
    };
    let mut response = ModalFormResponse {
        form_id: 3,
        response_data: Some(b"[true,4]".to_vec()),
        cancel_reason: None,
    };
    assert_eq!(form.request(3)?.form_id, 3);
    assert!(form.validate(&response)?.is_some());
    response.response_data = Some(b"[true,40]".to_vec());
    assert!(form.validate(&response).is_err());
    Ok(())
}
