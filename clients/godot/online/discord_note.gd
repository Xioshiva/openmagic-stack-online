class_name DiscordNote
extends RefCounted
## Shows the host's Discord bot which room to listen for, so that nobody has to copy a key. It is a file for programs of the
## same user on this computer, and discord/README.md of openmagic-stack-online says what the bot does with it. The key in it lets
## somebody say who is talking in this room, and nothing else. It is still nobody's business, so it is in no message and no log.

## The bot looks in the same place. Tests change it.
static var file := OS.get_data_dir().path_join("openmagic-stack").path_join("room-for-discord.txt")


## Gets a new key from the server and writes it down with the room. A bot with an older key has to go. Only for the host.
static func show_room(client: OnlineClient) -> bool:
	var key := await client.voice_key()
	var seat := client.seat_to_keep()
	if not key or not seat:
		return false
	DirAccess.make_dir_recursive_absolute(file.get_base_dir())
	return OnlineSeat.write_secret(file, "Server: %s\nRoom: %s\nKey: %s\n" % [seat.address, seat.room, key])


## The key of this client's room, if the file is about that room, or "".
static func key_for(client: OnlineClient) -> String:
	return _shown(client.seat_to_keep()).get("key", "")


## The address of the server that the file is about, or "".
static func server() -> String:
	return _read().get("server", "")


static func _shown(seat: Dictionary) -> Dictionary:
	var now := _read()
	return now if seat and now and now.server == seat.address and now.room == seat.room else {}


static func _read() -> Dictionary:
	var lines := FileAccess.get_file_as_string(file).strip_edges().split("\n") if FileAccess.file_exists(file) else PackedStringArray()
	return {"server": lines[0].trim_prefix("Server: "), "room": lines[1].trim_prefix("Room: "), "key": lines[2].trim_prefix("Key: ")} if lines.size() == 3 else {}


## Takes the file away when the seat of this client is gone.
static func follow(client: OnlineClient) -> void:
	client.seat_lost.connect(forget)


## Takes the file away if it is about a room to which nobody can come back, or whose server ends with this program. For when
## the program begins and ends.
static func tidy() -> void:
	var kept := OnlineSeat.kept()
	if kept.get("home") or not _shown(kept):
		forget()


static func forget() -> void:
	for path: String in [file, file + ".new"]:
		if FileAccess.file_exists(path):
			DirAccess.remove_absolute(path)
