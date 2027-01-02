class_name HomeServer
extends Node
## The game server on the computer of whoever hosts. The table starts it when its player hosts a game, and not before.
## Everybody in the home network can reach it then, and behind a usual router nobody from the internet. It ends with the
## table: it saves its rooms and stops as soon as the pipe to it is closed, also when the table crashes. On Linux and macOS,
## another program that the table started meanwhile holds that pipe open too, until it ends. The table starts none but bots,
## which end with it.

## Where the program is, beside that of the table. Whoever plays from the source has this folder in the project.
const FOLDER := "server"
## For how long the server may take to start, in milliseconds. A virus scanner may want to read all of it first.
const PATIENCE := 30000
## For how long an old one may take to save its rooms and end.
const LEAVING := 8000
## So much of what the server says is kept, to tell why it did not start.
const WORDS := 2000

## Tests change these three. The first port is the one that the server's own start files use. The others are for when
## something else has it.
static var ports: Array[int] = [OnlineClient.PORT, 7787, 7797]
## The rooms are kept, so that a game goes on after the table was closed.
static var rooms := "user://online-rooms"
static var folders: Array[String] = []

## Who can reach the server. A check of the program needs nobody else.
var listens := "0.0.0.0"
## The names of the others in a room of this server, as far as this player knows. While there are any, the window does not
## close by itself when the player wants to close it. Whoever puts the program together asks them first.
var guests: Array[String] = []:
	set(now):
		guests = now
		if is_inside_tree():
			get_tree().auto_accept_quit = now.is_empty()

var _port := 0
var _pid := 0
var _out: FileAccess
var _err: FileAccess
var _said := ""
## One that was told to end.
var _leaving := 0


func _init() -> void:
	process_mode = PROCESS_MODE_ALWAYS


## The program of the server, or "" if this table came without it.
static func program() -> String:
	var file := "online-server.exe" if OS.get_name() == "Windows" else "online-server"
	var places := folders.duplicate()
	if not places:
		places.append(OS.get_executable_path().get_base_dir().path_join(FOLDER))
		if OS.has_feature("editor"):
			places.append(ProjectSettings.globalize_path("res://").path_join(FOLDER))
	for place in places:
		if FileAccess.file_exists(place.path_join(file)):
			return place.path_join(file)
	return ""


func is_running() -> bool:
	return _pid != 0


func address() -> String:
	return "127.0.0.1:%d" % _port


## Whether this player's seat is on this server.
func has(client: OnlineClient) -> bool:
	return is_running() and client.seat_to_keep().get("address", "") == OnlineClient.address_of(address())


## Keeps up to date who else is here, and lets the server end when the player has left its room and nobody else is in it.
## Their way back to a game then says that the game is on this server, see OnlineSeat.
func follow(client: OnlineClient) -> void:
	client.room_changed.connect(func(room: Dictionary) -> void:
		if not has(client):
			return
		var others: Array[String] = []
		for at: int in room.seats.size():
			var one: Dictionary = room.seats[at]
			if at != room.you and one.kind not in ["free", "bot"] and one.get("connected", true):
				others.append(one.name)
		guests = others
		if room.phase == "playing":
			OnlineSeat.keep(client, {"home": true}))
	client.seat_lost.connect(func() -> void:
		if guests.is_empty():
			stop())


## Makes sure that there is a server, and returns {type: "done", address}, or an error with a message. Somebody may have
## started one by hand, which is as good. `own`: only this one will do, because it has a room that is needed.
func start(port := ports[0], own := false) -> Dictionary:
	if is_running():
		return _done(address())
	var file := program()
	if not file:
		if not own and await _is_server(port):
			return _done("127.0.0.1:%d" % port)
		return _error("This table came without the game server: the folder \"%s\" beside it is missing. Get the newest version of the table, or start a server by hand." % FOLDER)
	_make_startable(file)
	await ended()
	for one: int in [port] + ports.filter(func(other: int) -> bool: return other != port):
		var why := await _try(file, one)
		if not why:
			return _done(address())
		if not is_taken(why, one):
			return _error("The game server did not start. %s" % why)
		if not own and await _is_server(one):
			return _done("127.0.0.1:%d" % one)
	return _error("The game server did not start, because other programs use its ports %s." % ", ".join(PackedStringArray(ports.map(str))))


## It saves its rooms, and ends by itself. Nobody has to wait for that.
func stop() -> void:
	if is_running():
		_leaving = _pid
	_forget()


func _exit_tree() -> void:
	stop()


static func _done(at: String) -> Dictionary:
	return {"type": "done", "address": at}


static func _error(message: String) -> Dictionary:
	return {"type": "error", "code": "server", "message": message}


## Whether the server's last words say that it did not get its port. It tells the address first, and then what the
## system says about it, in any language.
static func is_taken(words: String, port: int) -> bool:
	return words.contains(":%d: " % port)


## Some programs that unpack a zip forget what may be started.
static func _make_startable(file: String) -> void:
	if OS.get_name() == "Windows":
		return
	var now := FileAccess.get_unix_permissions(file)
	if not now & FileAccess.UNIX_EXECUTE_OWNER:
		FileAccess.set_unix_permissions(file, now | FileAccess.UNIX_EXECUTE_OWNER)


## Returns "" when the server runs, or why it does not.
func _try(file: String, port: int) -> String:
	var wants := ["--listen", "%s:%d" % [listens, port], "--data", ProjectSettings.globalize_path(rooms), "--stop-with-stdin"]
	var page := file.get_base_dir().path_join("web")
	if DirAccess.dir_exists_absolute(page):
		wants.append_array(["--web", page])
	var pipes := OS.execute_with_pipe(file, wants, false)
	if not pipes:
		return "The system does not let it."
	_out = pipes.stdio
	_err = pipes.stderr
	_pid = pipes.pid
	_port = port
	_said = ""
	var end := Time.get_ticks_msec() + PATIENCE
	while is_running():
		if _said.contains("Listening on"):
			return ""
		if Time.get_ticks_msec() > end:
			stop()
			return "It does not answer."
		await get_tree().process_frame
	return _said.strip_edges() if _said.strip_edges() else "It ended at once."


func _process(_delta: float) -> void:
	if not is_running():
		return
	# It would stand still if nobody read what it says.
	var runs := OS.is_process_running(_pid)
	for pipe: FileAccess in [_out, _err]:
		var words := pipe.get_buffer(4096)
		if words:
			_said = (_said + words.get_string_from_utf8()).right(WORDS)
	if not runs:
		_forget()


func _forget() -> void:
	if is_running() and DiscordNote.server() == OnlineClient.address_of(address()):
		# A server knows its keys only for as long as it runs.
		DiscordNote.forget()
	for pipe: FileAccess in [_out, _err]:
		if pipe:
			pipe.close()
	_out = null
	_err = null
	_pid = 0
	guests = []


## Waits until the old one has saved its rooms, because two at once would write into the same. Returns whether it ended.
func ended() -> bool:
	var end := Time.get_ticks_msec() + LEAVING
	# The system tells only once that it has ended.
	while _leaving:
		if not OS.is_process_running(_leaving):
			_leaving = 0
		elif Time.get_ticks_msec() > end:
			_leaving = 0
			return false
		else:
			await get_tree().process_frame
	return true


## Whether a game server answers at this port of this computer.
func _is_server(port: int) -> bool:
	var ask := HTTPRequest.new()
	ask.timeout = 3
	add_child(ask)
	var good := false
	if ask.request("http://127.0.0.1:%d/health" % port) == OK:
		var answer: Array = await ask.request_completed
		good = answer[0] == HTTPRequest.RESULT_SUCCESS and answer[1] == 200 and (answer[3] as PackedByteArray).get_string_from_utf8().strip_edges() == "ok"
	ask.queue_free()
	return good
