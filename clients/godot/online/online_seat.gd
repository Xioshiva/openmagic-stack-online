class_name OnlineSeat
extends RefCounted
## Keeps the player's seat in a file, for when the program ends before the game does. Its token is as good as a password:
## whoever has it can play from this seat. So it is in a file of its own, which nobody else on this computer may read, and
## is in no saved game, no settings and no message. The file is there while a game goes on, and gone when that is over or
## the seat is given up. Before and after a game, only the client knows the token.

## Tests change it.
static var file := "user://online_seat.json"


## Keeps the file up to date for as long as this client is there.
static func follow(client: OnlineClient) -> void:
	client.room_changed.connect(func(room: Dictionary) -> void:
		if room.phase == "playing":
			keep(client, {"with": others(client)})
		elif room.phase == "over":
			forget(client))
	client.seat_lost.connect(func() -> void: forget(client))


## The names of the other people in the room, or only of those whose programs are connected.
static func others(client: OnlineClient, connected := false) -> Array[String]:
	var out: Array[String] = []
	for at: int in client.room.seats.size():
		var one: Dictionary = client.room.seats[at]
		if at != client.seat and one.kind == "player" and (one.get("connected", false) or not connected):
			out.append(one.name)
	return out


## Writes down the seat of this client. What `more` holds is kept as well, until it is another seat.
static func keep(client: OnlineClient, more := {}) -> bool:
	var seat := client.seat_to_keep()
	if not seat:
		return false
	var before := kept()
	var now := before.duplicate() if before.get("token") == seat.token else {}
	now.merge(seat, true)
	now.merge(more, true)
	if now == before:
		return true
	return write_secret(file, JSON.stringify(now))


## Writes a file that nobody else on this computer may read.
static func write_secret(path: String, text: String) -> bool:
	# First beside the old one, so that a crash in between does not take both.
	var out := FileAccess.open(path + ".new", FileAccess.WRITE)
	if not out:
		return false
	if OS.get_name() != "Windows":
		# On Windows the folder of a user is closed to the others already.
		FileAccess.set_unix_permissions(path + ".new", FileAccess.UNIX_READ_OWNER | FileAccess.UNIX_WRITE_OWNER)
	var done := out.store_string(text)
	out.close()
	return done and DirAccess.rename_absolute(path + ".new", path) == OK


## What was kept, for OnlineClient.come_back, or nothing.
static func kept() -> Dictionary:
	var reader := JSON.new()
	if not FileAccess.file_exists(file) or reader.parse(FileAccess.get_file_as_string(file)) != OK:
		return {}
	var found: Variant = OnlineMessage.whole(reader.data)
	return found if found is Dictionary and ["address", "room", "token"].all(func(field: String) -> bool: return OnlineMessage.words(found, field) != "") else {}


## Deletes the file, unless it is about another seat than this client's.
static func forget(client: OnlineClient) -> void:
	if kept().get("token", "") not in ["", client.seat_to_keep().get("token")]:
		return
	give_up()


## Deletes the file, whoever it is about. The server does not hear of it, so the others wait for as long as they want to.
static func give_up() -> void:
	for path: String in [file, file + ".new"]:
		if FileAccess.file_exists(path):
			DirAccess.remove_absolute(path)
