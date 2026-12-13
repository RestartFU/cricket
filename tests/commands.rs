use cricket::command::{Argument, Definition, Kind, Parameter};
#[test]
fn relative_and_quoted() {
    let command = Definition {
        name: "go".into(),
        description: String::new(),
        aliases: vec![],
        overloads: vec![vec![
            Parameter {
                name: "who".into(),
                kind: Kind::Target,
                optional: false,
            },
            Parameter {
                name: "destination".into(),
                kind: Kind::Position,
                optional: false,
            },
        ]],
    };
    assert_eq!(
        command
            .parse("\"Alex Stone\" ~-1 ~ 7", [10., 2., 30.])
            .unwrap(),
        vec![
            Argument::Target("Alex Stone".into()),
            Argument::Position([9., 2., 7.])
        ]
    );
    assert!(command.parse("Alex 10 20 NaN", [0.; 3]).is_err());
    assert!(command.parse("Alex ~ ~ ~ extra", [0.; 3]).is_err());
}
