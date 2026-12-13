use anyhow::Result;
use cricket::{
    Config, Handler, Player, Server,
    command::Definition,
    ui::{Form, Title},
    world::Dimension,
};

struct Lobby;

impl Handler for Lobby {
    fn join(&mut self, player: &mut Player) {
        let _ = player.title(&Title::new("Welcome to Cricket"));
        player.message("Use /nether to visit the Nether.");
    }

    fn form_response(
        &mut self,
        player: &mut Player,
        _id: u32,
        response: Option<serde_json::Value>,
    ) {
        if response == Some(true.into())
            && let Err(err) = player.change_dimension(Dimension::Nether, [0.5, 5., 0.5])
        {
            player.message(&err.to_string());
        }
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    let mut server = Server::bind(Config::offline_local()).await?;
    server.set_handler(Lobby);
    server.commands.register(
        Definition {
            name: "nether".into(),
            description: "Travel to the Nether".into(),
            aliases: vec![],
            overloads: vec![],
        },
        |player, _| {
            player.show_form(Form::Modal {
                title: "Destination".into(),
                content: "Travel to the Nether?".into(),
                button1: "Travel".into(),
                button2: "Stay".into(),
            })?;
            Ok(Vec::new())
        },
    )?;
    println!("Listening on {}", server.local_addr()?);
    server
        .serve_until(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await
}
