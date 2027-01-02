//! The part that talks to Discord. Everything else works, and is tested, without it.

use online_discord::ears::Ears;
use online_discord::matching::Person;
use online_discord::server::{read_key, room_of_the_table, Place};
use online_discord::sound::Sounds;
use serenity::all::{
    async_trait, ChannelId, CommandInteraction, CommandOptionType, Context, CreateAllowedMentions, CreateCommand,
    CreateCommandOption, CreateMessage, EditInteractionResponse, EventHandler, GatewayError, GatewayIntents, Guild,
    GuildId, Http, HttpError, Interaction, Member, Mentionable, Message, Permissions, Ready, ResolvedValue, UserId,
    VoiceState,
};
use songbird::driver::DecodeMode;
use songbird::events::context_data::DisconnectReason;
use songbird::packet::Packet;
use songbird::{Config, CoreEvent, Event, EventContext, Songbird};
use std::collections::HashMap;
use std::error::Error;
use std::fmt::Write;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;
use tokio::sync::{mpsc, oneshot};
use tokio::time::sleep;

/// `GUILDS` tells about channels, `GUILD_VOICE_STATES` who is in them. Neither is privileged.
pub const INTENTS: GatewayIntents = GatewayIntents::GUILDS.union(GatewayIntents::GUILD_VOICE_STATES);
/// To see the voice channel, join it, and say in its chat that the bot listens.
pub const PERMISSIONS: Permissions = Permissions::VIEW_CHANNEL
    .union(Permissions::CONNECT)
    .union(Permissions::SEND_MESSAGES);

/// Copies of it are the same bot.
#[derive(Clone)]
pub struct Bot {
    /// The address of the game server.
    server: Arc<str>,
    voice: Arc<Songbird>,
    /// At most one in each Discord server, because a bot can only be in one voice channel there.
    tables: Arc<tokio::sync::Mutex<HashMap<GuildId, Table>>>,
}

/// A voice channel that the bot listens in.
struct Table {
    channel: ChannelId,
    /// Who wanted it.
    starter: UserId,
    ears: Arc<Ears>,
}

/// Gets the packets of sound from songbird and passes on what is in them. Nothing keeps it.
#[derive(Clone)]
struct Hearing {
    ears: Arc<Ears>,
    sounds: Arc<Mutex<Sounds>>,
    lost: mpsc::UnboundedSender<()>,
}

#[async_trait]
impl songbird::EventHandler for Hearing {
    async fn act(&self, context: &EventContext<'_>) -> Option<Event> {
        let mut sounds = self.sounds.lock().unwrap_or_else(PoisonError::into_inner);
        match context {
            EventContext::SpeakingStateUpdate(speaking) => {
                if let Some(user) = speaking.user_id {
                    sounds.belongs(speaking.ssrc, user.0);
                }
            }
            EventContext::RtpPacket(data) => {
                let packet = data.rtp();
                let (stream, body) = (packet.get_ssrc(), packet.payload());
                let end = body.len().saturating_sub(data.payload_end_pad);
                let sound = body.get(data.payload_offset..end).unwrap_or_default();
                // The sound of those without a seat is not even decoded.
                let wanted = |user| self.ears.with(|l| l.speaks(user));
                if !sound.is_empty() && sounds.owner(stream).is_some_and(wanted) {
                    sounds.decode(stream, sound);
                }
            }
            // Comes every 20 milliseconds.
            EventContext::VoiceTick(_) => self.ears.hear(&sounds.take()),
            EventContext::DriverDisconnect(data) if data.reason != Some(DisconnectReason::Requested) => {
                let _ = self.lost.send(());
            }
            _ => {}
        }
        None
    }
}

/// Songbird with what listening needs: by default it throws the sound of others away.
pub fn voice() -> Arc<Songbird> {
    Songbird::serenity_from_config(Config::default().decode_mode(DecodeMode::Decrypt))
}

fn commands() -> Vec<CreateCommand> {
    let text = |name, about| CreateCommandOption::new(CommandOptionType::String, name, about);
    let number = CreateCommandOption::new(
        CommandOptionType::Integer,
        "number",
        "The number that /who shows, or 0 if you do not play",
    );
    vec![
        CreateCommand::new("listen")
            .description("Listen in your voice channel, so that the characters at the table move their mouths")
            .add_option(text(
                "key",
                "Paste what the game copies for the host. Not needed if your 3D table shows me the room",
            ))
            .add_option(text("room", "The code of the room, only if you have the key alone")),
        CreateCommand::new("seat")
            .description("Say which seat at the table is yours, if the bot does not find out by your name")
            .add_option(number.min_int_value(0).required(true)),
        CreateCommand::new("who").description("Show who in the voice channel belongs to which seat"),
        CreateCommand::new("stop").description("Stop listening and leave the voice channel"),
    ]
}

#[async_trait]
impl EventHandler for Bot {
    async fn ready(&self, _: Context, ready: Ready) {
        let (name, servers) = (&ready.user.name, ready.guilds.len());
        println!("Signed in to Discord as {name}, in {servers} Discord server(s). Stop with Ctrl+C.");
        let (id, permissions) = (ready.application.id, PERMISSIONS.bits());
        println!("To invite the bot, open this address in a browser:");
        println!("https://discord.com/oauth2/authorize?client_id={id}&scope=bot+applications.commands&permissions={permissions}&integration_type=0");
    }

    /// Comes for every Discord server that the bot is in, at the start and after an invitation.
    async fn guild_create(&self, context: Context, guild: Guild, _: Option<bool>) {
        if let Err(error) = guild.id.set_commands(&context.http, commands()).await {
            eprintln!(
                "The commands could not be registered in a Discord server: {}",
                describe(&error)
            );
        }
    }

    async fn voice_state_update(&self, context: Context, _: Option<VoiceState>, new: VoiceState) {
        if let Some(guild) = new.guild_id {
            self.look_around(&context, guild).await;
        }
    }

    async fn interaction_create(&self, context: Context, interaction: Interaction) {
        let Interaction::Command(command) = interaction else {
            return;
        };
        let Some(guild) = command.guild_id else { return };
        // Only the caller sees the answer, because the key is a secret.
        if let Err(error) = command.defer_ephemeral(&context.http).await {
            eprintln!("A command could not be answered: {}", describe(&error));
            return;
        }
        let answer = match command.data.name.as_str() {
            "listen" => self.listen(&context, &command, guild).await,
            "seat" => self.seat(&command, guild).await,
            "who" => self.who(guild).await,
            "stop" => self.stop(&context, &command, guild).await,
            _ => Err("I do not know this command.".into()),
        };
        let answer = EditInteractionResponse::new()
            .content(answer.unwrap_or_else(|no| no))
            .allowed_mentions(CreateAllowedMentions::new());
        if let Err(error) = command.edit_response(&context.http, answer).await {
            eprintln!("A command could not be answered: {}", describe(&error));
        }
    }
}

/// What the caller gets to read: that it worked, or why not.
type Answer = Result<String, String>;

const HOW_TO_GET_A_KEY: &str = "In the room of the game, its host clicks the button about Discord, \
    and then \"Copy\" in the browser. Paste all that was copied into `key`. After \"Show who talks on Discord\" at a 3D table \
    on my computer, `/listen` alone is enough.";
const NOT_HERE: &str = "I do not listen in this Discord server at the moment. Start me with `/listen`.";

impl Bot {
    pub fn new(server: &str, voice: Arc<Songbird>) -> Bot {
        Bot {
            server: server.into(),
            voice,
            tables: Default::default(),
        }
    }

    async fn listen(&self, context: &Context, command: &CommandInteraction, guild: GuildId) -> Answer {
        let starter = command.user.id;
        let channel =
            channel_of(context, guild, starter).ok_or("Join a voice channel first, and then call me again.")?;
        let place = self.place(context, command).await?;
        // Nobody else comes in between until this is done.
        let mut tables = self.tables.lock().await;
        if let Some(old) = tables.get(&guild) {
            may_stop(old, command)?;
        }
        // The old connection goes first. Otherwise a new one with the same key would throw it out.
        if let Some(old) = tables.remove(&guild) {
            self.leave(&context.http, guild, old, "I was called again, so I stop here.")
                .await;
        }
        self.be_outside(context, guild).await;
        let (ears, over) = Ears::attach(place).await?;
        let ears = Arc::new(ears);
        ears.with(|l| l.set_people(people_in(context, guild, channel)));

        // People have to know it before it begins, so without this message there is no listening.
        let notice = say(&context.http, channel, &greeting(starter)).await.map_err(|error| {
            let why = describe(&error);
            format!("I cannot write into the chat of your voice channel, so I do not listen there either. {why}")
        })?;
        let (tell, lost) = mpsc::unbounded_channel();
        let sounds = Default::default();
        self.join(
            guild,
            channel,
            Hearing {
                ears: ears.clone(),
                sounds,
                lost: tell,
            },
        )
        .await
        .map_err(|error| format!("I could not join your voice channel: {error}."))
        .inspect_err(|_| delete(context, notice))?;
        self.watch(context, guild, &ears, over, lost);
        tables.insert(guild, Table { channel, starter, ears });
        Ok("I am listening. `/who` shows whom I have matched with a seat, and `/stop` ends it.".into())
    }

    async fn place(&self, context: &Context, command: &CommandInteraction) -> Result<Place, String> {
        let (url, mut room, mut key) = (self.server.to_string(), String::new(), String::new());
        for option in command.data.options() {
            match (option.name, option.value) {
                ("room", ResolvedValue::String(text)) => room = text.trim().into(),
                ("key", ResolvedValue::String(text)) => key = text.trim().into(),
                _ => {}
            }
        }
        if let Some(both) = read_key(&key) {
            (room, key) = both;
        }
        if !room.is_empty() && !key.is_empty() {
            return Ok(Place { url, room, key });
        }
        if !key.is_empty() {
            return Err(format!("What you pasted has no room in it. {HOW_TO_GET_A_KEY}"));
        }
        // The note is for the person at this computer, and nobody else in Discord may use it.
        if !owns_the_bot(context, command.user.id).await {
            return Err(format!(
                "The host of the game shows me the room with a key. {HOW_TO_GET_A_KEY}"
            ));
        }
        room_of_the_table(&url)
            .ok_or_else(|| format!("No 3D table on my computer shows me a room at the moment. {HOW_TO_GET_A_KEY}"))
    }

    async fn join(&self, guild: GuildId, channel: ChannelId, hearing: Hearing) -> songbird::error::JoinResult<()> {
        // Some events come while joining, so this has to be there before.
        let call = self.voice.get_or_insert(guild);
        {
            let mut call = call.lock().await;
            call.remove_all_global_events();
            for event in [
                CoreEvent::SpeakingStateUpdate,
                CoreEvent::RtpPacket,
                CoreEvent::VoiceTick,
                CoreEvent::DriverDisconnect,
            ] {
                call.add_global_event(event.into(), hearing.clone());
            }
        }
        let joined = self.voice.join(guild, channel).await;
        if let Err(error) = &joined {
            let why = error.source().map(|e| format!(": {e}")).unwrap_or_default();
            eprintln!("The bot could not join a voice channel, {error}{why}");
            self.drop_call(guild).await;
        }
        joined.map(|_| ())
    }

    /// Leaves the voice channel, and forgets who listens to it.
    async fn drop_call(&self, guild: GuildId) {
        if let Some(call) = self.voice.get(guild) {
            call.lock().await.remove_all_global_events();
        }
        // Fails if we have been thrown out already.
        let _ = self.voice.remove(guild).await;
    }

    /// Waits until Discord has confirmed that we left the last voice channel. Otherwise that would
    /// look as if we were thrown out of the next one. We may also still be in one because the
    /// program ended suddenly.
    async fn be_outside(&self, context: &Context, guild: GuildId) {
        let own = context.cache.current_user().id;
        for _ in 0..2 {
            for _ in 0..20 {
                if channel_of(context, guild, own).is_none() {
                    return;
                }
                sleep(Duration::from_millis(100)).await;
            }
            let _ = self.voice.get_or_insert(guild).lock().await.leave().await;
        }
    }

    /// Ends it when the game server or the voice channel does.
    fn watch(
        &self,
        context: &Context,
        guild: GuildId,
        ears: &Arc<Ears>,
        over: oneshot::Receiver<String>,
        mut lost: mpsc::UnboundedReceiver<()>,
    ) {
        let (bot, http, ears) = (self.clone(), context.http.clone(), Arc::downgrade(ears));
        tokio::spawn(async move {
            let why = tokio::select! {
                Ok(why) = over => why,
                Some(()) = lost.recv() => "The connection to the voice channel is lost.".into(),
                // Somebody used `/stop`.
                else => return,
            };
            let mut tables = bot.tables.lock().await;
            let same = |t: &mut Table| std::ptr::eq(Arc::as_ptr(&t.ears), ears.as_ptr());
            if let Some(table) = tables
                .get_mut(&guild)
                .is_some_and(same)
                .then(|| tables.remove(&guild))
                .flatten()
            {
                let why = format!("{why} So I do not listen any more. To go on, use `/listen` again.");
                bot.leave(&http, guild, table, &why).await;
            }
        });
    }

    async fn leave(&self, http: &Http, guild: GuildId, table: Table, why: &str) {
        self.drop_call(guild).await;
        if let Err(error) = say(http, table.channel, why).await {
            eprintln!("A message could not be sent: {}", describe(&error));
        }
    }

    /// Leaves every voice channel, before the program ends.
    pub async fn leave_all(&self, http: &Http) {
        for (guild, table) in self.tables.lock().await.drain() {
            self.leave(
                http,
                guild,
                table,
                "I am being switched off, so I do not listen any more.",
            )
            .await;
        }
    }

    async fn stop(&self, context: &Context, command: &CommandInteraction, guild: GuildId) -> Answer {
        let mut tables = self.tables.lock().await;
        may_stop(tables.get(&guild).ok_or(NOT_HERE)?, command)?;
        if let Some(table) = tables.remove(&guild) {
            let why = format!(
                "{} has stopped me. I do not listen any more.",
                command.user.id.mention()
            );
            self.leave(&context.http, guild, table, &why).await;
        }
        Ok("I have left the voice channel.".into())
    }

    async fn seat(&self, command: &CommandInteraction, guild: GuildId) -> Answer {
        let number = match command.data.options().first().map(|o| &o.value) {
            Some(ResolvedValue::Integer(number)) => usize::try_from(*number).unwrap_or(usize::MAX),
            _ => return Err("Which seat?".into()),
        };
        let tables = self.tables.lock().await;
        let table = tables.get(&guild).ok_or(NOT_HERE)?;
        let claimed = table.ears.with(|l| l.claim(command.user.id.get(), number))?;
        Ok(match claimed {
            Some(player) => format!("You are {} in seat {number}.", plain(&player)),
            None => "You have no seat, and I do not measure your voice.".into(),
        })
    }

    async fn who(&self, guild: GuildId) -> Answer {
        let tables = self.tables.lock().await;
        let table = tables.get(&guild).ok_or(NOT_HERE)?;
        let mention = |p: &Person| UserId::new(p.user).mention().to_string();
        let mut text = format!("I listen in {} for these players:\n", table.channel.mention());
        table.ears.with(|l| {
            for (number, name, who) in l.table() {
                let name = plain(name);
                let _ = match who {
                    Some(person) => writeln!(text, "{number}. {name}: {}", mention(person)),
                    None => writeln!(
                        text,
                        "{number}. {name}: I do not know who that is. `/seat number:{number}` tells me"
                    ),
                };
            }
            let others: Vec<String> = l.others().into_iter().map(mention).collect();
            if !others.is_empty() {
                let _ = writeln!(text, "In the voice channel without a seat: {}", others.join(", "));
            }
            if !l.has_heard() {
                text += "I have not heard any sound yet.\n";
            }
        });
        if table.ears.is_away() {
            text += "The connection to the game server is lost. I am trying to get it back.\n";
        }
        Ok(text.trim_end().into())
    }

    /// Somebody has come, gone or changed their name, or we were moved ourselves.
    async fn look_around(&self, context: &Context, guild: GuildId) {
        let mut tables = self.tables.lock().await;
        let Some(table) = tables.get(&guild) else { return };
        let own = context.cache.current_user().id;
        let people = people_in(context, guild, table.channel);
        let why = if channel_of(context, guild, own) != Some(table.channel) {
            // In another channel, nobody has been told that we listen.
            "I was taken out of this voice channel, so I do not listen any more."
        } else if people.is_empty() {
            "Everybody has left, so I have left, too."
        } else {
            table.ears.with(|l| l.set_people(people));
            return;
        };
        if let Some(table) = tables.remove(&guild) {
            self.leave(&context.http, guild, table, why).await;
        }
    }
}

/// What everybody in the voice channel gets to read.
fn greeting(starter: UserId) -> String {
    format!(
        "**I listen in this voice channel from now on**, because {} asked me to.\n\
        I measure how loud each player speaks, and tell the game server that number a few times a second, so that \
        the characters at the table move their mouths. I do not record anything, do not understand what you \
        say, and keep nothing.\n\
        `/who` shows whom I have matched with a seat. With `/seat number:0` I do not measure you. `/stop` ends it, for {} \
        and for everybody who may move members.",
        starter.mention(),
        starter.mention()
    )
}

/// Whether the bot is this person's own, or their team's.
async fn owns_the_bot(context: &Context, user: UserId) -> bool {
    let Ok(about) = context.http.get_current_application_info().await else {
        return false;
    };
    let in_team = about.team.is_some_and(|t| t.members.iter().any(|m| m.user.id == user));
    in_team || about.owner.is_some_and(|o| o.id == user)
}

fn may_stop(table: &Table, command: &CommandInteraction) -> Result<(), String> {
    let permissions = command.member.as_ref().and_then(|m| m.permissions).unwrap_or_default();
    let moderator = permissions.intersects(Permissions::MOVE_MEMBERS | Permissions::ADMINISTRATOR);
    match moderator || command.user.id == table.starter {
        true => Ok(()),
        false => Err(format!(
            "I listen in {} at the moment. Only {} or somebody who may move members can end that.",
            table.channel.mention(),
            table.starter.mention()
        )),
    }
}

/// The voice channel that somebody is in.
fn channel_of(context: &Context, guild: GuildId, user: UserId) -> Option<ChannelId> {
    context.cache.guild(guild)?.voice_states.get(&user)?.channel_id
}

/// Everybody in the voice channel except bots.
fn people_in(context: &Context, guild: GuildId, channel: ChannelId) -> Vec<Person> {
    let Some(guild) = context.cache.guild(guild) else {
        return vec![];
    };
    let here = guild.voice_states.values().filter(|s| s.channel_id == Some(channel));
    let members = here.filter_map(|s| s.member.as_ref().or_else(|| guild.members.get(&s.user_id)));
    let mut people: Vec<Person> = members.filter(|m| !m.user.bot).map(person).collect();
    people.sort_by_key(|p| p.user);
    people
}

/// What others see comes first: the nickname in this Discord server, if there is one.
fn person(member: &Member) -> Person {
    let user = &member.user;
    let mut names = vec![
        member.display_name().to_string(),
        user.display_name().to_string(),
        user.name.clone(),
    ];
    names.dedup();
    Person {
        user: user.id.get(),
        names,
    }
}

/// Writes into a channel without calling anybody.
async fn say(http: &Http, channel: ChannelId, text: &str) -> serenity::Result<Message> {
    let nobody = CreateAllowedMentions::new();
    let message = CreateMessage::new().content(text).allowed_mentions(nobody);
    channel.send_message(http, message).await
}

fn delete(context: &Context, message: Message) {
    let http = context.http.clone();
    tokio::spawn(async move { message.delete(&http).await });
}

/// A player's name without the signs that Discord would take as formatting.
fn plain(name: &str) -> String {
    let special = |c| "\\*_~`|<>#@[]()-".contains(c);
    name.chars()
        .flat_map(|c| special(c).then_some('\\').into_iter().chain([c]))
        .collect()
}

/// What went wrong, in words for people. Not the library's own words, because those can
/// contain addresses with secrets.
pub fn describe(error: &serenity::Error) -> String {
    use serenity::Error as E;
    match error {
        E::Http(HttpError::UnsuccessfulRequest(r)) => {
            format!("Discord says: {} (status {}).", r.error.message, r.status_code.as_u16())
        }
        E::Http(_) => "Discord cannot be reached.".into(),
        E::Gateway(GatewayError::InvalidAuthentication) => {
            "Discord does not know this token. Copy it again from the page \"Bot\" in the Developer Portal.".into()
        }
        E::Gateway(_) => "The connection to Discord is lost.".into(),
        _ => "Something unexpected went wrong with Discord.".into(),
    }
}
