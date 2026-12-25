use hub_guard::control::Reply;

pub fn reply(reply: &Reply) {
    match reply {
        Reply::Done => println!("done"),
        Reply::Error(message) => println!("refused: {message}"),
        Reply::Status(node) => {
            println!("node      {}", node.node_id);
            println!("name      {}", node.node_name);
            println!("relay     {}", node.relay_address);
            println!("locked    {}", node.locked);
            println!("ready     {}", node.ready);
            println!("clients   {}", node.clients);
            println!("grants    {}", node.open_grants);
        }
        Reply::Clients(clients) => {
            for client in clients {
                println!(
                    "{}  {:?}  {}  {}",
                    client.id,
                    client.role,
                    client.apps.join(","),
                    client.name
                );
            }
        }
        Reply::Grants(grants) => {
            for grant in grants {
                println!(
                    "{}  {}  {} s left  {} streams",
                    grant.client, grant.app, grant.remaining_s, grant.open_streams
                );
            }
        }
        Reply::Closed { was_open } => {
            println!("{}", if *was_open { "closed" } else { "was not open" });
        }
        Reply::Revoked { clients } => println!("revoked {clients}"),
        Reply::Locked { closed_grants } => println!("locked, closed {closed_grants} grants"),
        Reply::Enrolment(step) => println!("{step:?}"),
    }
}
