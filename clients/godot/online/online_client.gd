class_name OnlineClient
extends Node
## A seat in a room of a game server, as in docs/PROTOCOL.md. It is a node because the connection has to be read at every
## frame, whatever else goes on, and because it lives longer than one game.
##
## Every request can be awaited, `await client.ask({...})`, or sent without a care for the answer, `client.tell({...})`.
## A lost connection comes back by itself.

signal status_changed(now: Status)
## The room as in the protocol, with all its fields. Also in `room`.
signal room_changed(room: Dictionary)
## The game went on. `update.events` are those that did not come before. Also in `update`, and all events so far in `events`.
## `update.anew`: all events came once more. `update.went_back`: because the server crashed and lost the last moments.
signal updated(update: Dictionary)
signal said(seat: int, who: String, text: String)
## Somebody shows a feeling, also this player. `what` is a word from the protocol, or one that is not known here.
signal emoted(seat: int, what: String)
## Somebody speaks this loud now, from 0 to 1.
signal voiced(seat: int, level: float)
## What the client in another seat passed on. Anything can be in it.
signal signalled(from: int, data: Variant)
## An error that belongs to no request with an answer.
signal failed(code: String, message: String)
## The connection is over and does not come back by itself. `code` is one of `bye`, one of an error, or "lost".
signal ended(code: String, message: String)
## The seat is gone for good: given up, taken away, or its token fits nothing any more. `seat_to_keep` is empty after this.
signal seat_lost

## READY: connected, without a seat. RETURNING: the connection was lost, and this tries to get the seat back.
enum Status {OFF, CONNECTING, READY, SEATED, RETURNING}

const PROTOCOL := 1
const PORT := 7777
## Room for the longest messages, compressed, and for many short ones.
const INBOX := 8 * 1024 * 1024
const OUTBOX := 256 * 1024
const MOST_WAITING := 8192
## Goodbyes after which nobody should come back by themselves.
const FOR_GOOD: Array[String] = ["taken_over", "removed", "left"]
## What says that the token is worth nothing any more.
const WORTHLESS: Array[String] = ["left", "removed", "no_room", "token"]
## Answers to `resume` that another try may change.
const TRY_AGAIN: Array[String] = ["lost", "too_fast", "full", "broken"]
## Seconds between the tries to come back. The last one repeats.
const WAITS: Array[float] = [0.3, 1.0, 2.0, 4.0, 8.0, 15.0]
## Seconds to get a connection, and how long the server may be silent before we ask whether it is there and give up.
const OPENING := 12.0
const SILENT := 10.0
const GONE := 25.0
const CHAT := 200

## What is written into the server's log about this program.
var program := "godot"
## How often to try to come back before giving up: about half an hour.
var tries := 120
var status := Status.OFF:
	set(now):
		if now != status:
			status = now
			status_changed.emit(now)
## What the server said about itself: formats, bots, cards, key_needed, can.
var welcome := {}
var room := {}
var seat := -1
## The newest update, and everything that happened in its game, for whoever comes later.
var update := {}
var events: Array = []
## How many events there were. More than in `events` if the server left some out.
var seen := 0
## When it came, in milliseconds.
var update_at := 0
## The last lines: [{number, seat, who, text}]
var chat: Array[Dictionary] = []
var cards := OnlineCards.new()
## Why the connection is over, for the player.
var why := ""

var _address := ""
var _key := ""
var _code := ""
var _token := ""
var _peer: WebSocketPeer
## Reads long messages faster, if the program has it. Others read them with OnlineMessage alone.
var _reader: RefCounted = ClassDB.instantiate("MessageReader") if ClassDB.class_exists("MessageReader") else null
var _opening: Answer
var _open := {}  # id: Answer
var _next := 0
var _clock := 0.0
## Counts what the program wanted, so that nothing old goes on after something new was begun.
var _turn := 0
## The goodbye of the server, until the connection is closed.
var _bye := {}
## The player gave up the seat, so the end of the connection is no surprise.
var _leaves := false
## The number of the newest line of the chat. After coming back, the server tells the last ones again. Until the room
## comes, these are of them, and `_told` is the highest number among them.
var _heard := 0
var _hears_again := false
var _told := 0
## Whether all events of this game were asked for once more, and whether the server said yes.
enum {NO, ASKED, COMING}
var _anew := NO
var _went_back := false
var _record := ""
var _voice_key := ""
var _learning := {}  # card number: true
var _muted := {}  # name: true


## Waits for one message.
class Answer:
	signal came(message: Dictionary)


func _init() -> void:
	process_mode = PROCESS_MODE_ALWAYS


# ---- Coming and going ----

## "table.example.org" becomes "ws://table.example.org:7777/play". With https or wss it is the usual port behind a proxy.
static func address_of(typed: String) -> String:
	var text := typed.strip_edges()
	var kind := "ws"
	if "://" in text:
		var before := text.get_slice("://", 0).to_lower()
		kind = "wss" if before in ["wss", "https"] else "ws"
		text = text.get_slice("://", 1)
	var host := text.get_slice("/", 0)
	var path := text.substr(host.length()).trim_suffix("/")
	# The last colon of an IPv6 address is none before a port.
	var has_port := ":" in host.get_slice("]", host.get_slice_count("]") - 1)
	if kind == "ws" and not has_port and host:
		host += ":%d" % PORT
	return "%s://%s%s" % [kind, host, path if path.ends_with("/play") else path + "/play"] if host else ""


## Connects. Returns the server's welcome, or an error with `code` and `message`.
func open(address: String, key := "") -> Dictionary:
	_end()
	_address = address_of(address)
	_key = key
	_forget_seat()
	status = Status.CONNECTING
	var mine := _turn
	var answer := await _greet()
	if mine != _turn:
		return _error("lost", "Something else was begun.")
	if answer.type == "error":
		_end()
		return answer
	status = Status.READY
	return welcome


func is_open() -> bool:
	return status != Status.OFF


## Makes a room and sits down in it. `options` as in the protocol. `figure` says which character sits there, in a word that
## the tables of all players know.
func create(your_name: String, options := {}, figure := "") -> Dictionary:
	return await ask(_with_figure({"type": "create", "name": your_name, "options": options}, figure))


func join(code: String, your_name: String, figure := "") -> Dictionary:
	return await ask(_with_figure({"type": "join", "room": code.strip_edges().to_upper(), "name": your_name}, figure))


static func _with_figure(request: Dictionary, figure: String) -> Dictionary:
	if figure:
		request.figure = figure
	return request


## What to keep for coming back after the program was closed: {address, room, seat, token}. The token is a secret.
func seat_to_keep() -> Dictionary:
	return {"address": _address, "room": _code, "seat": seat, "token": _token} if _token else {}


## Sits down in a seat from `seat_to_keep` again. Returns the answer of the server.
func come_back(kept: Dictionary) -> Dictionary:
	var answer := await open(OnlineMessage.words(kept, "address"))
	if answer.type == "error":
		return answer
	_code = OnlineMessage.words(kept, "room")
	_token = OnlineMessage.words(kept, "token")
	answer = await _resume()
	if answer.type == "error":
		if answer.code in WORTHLESS:
			seat_lost.emit()
		_token = ""
	return answer


## Gives up the seat for good. During a game that is a defeat.
func leave() -> void:
	if status == Status.SEATED:
		_leaves = true
		await ask({"type": "leave"})
		seat_lost.emit()
		_token = ""
	close()


## Ends the connection. The seat stays ours for a while.
func close() -> void:
	_end()


func _exit_tree() -> void:
	_end()


func _resume() -> Dictionary:
	return await ask(_with_seen({"type": "resume", "room": _code, "token": _token}))


## Asks for the game again, with what happened since the last update.
func look() -> void:
	tell(_with_seen({"type": "look"}))


func _with_seen(request: Dictionary) -> Dictionary:
	return request.merged({"seen": seen, "game": update.game}) if update else request


func _greet() -> Dictionary:
	_peer = WebSocketPeer.new()
	_peer.inbound_buffer_size = INBOX
	_peer.outbound_buffer_size = OUTBOX
	_peer.max_queued_packets = MOST_WAITING
	_bye = {}
	_leaves = false
	_clock = 0
	if not _address or _peer.connect_to_url(_address) != OK:
		_peer = null
		return _error("address", "This is not an address of a server.")
	_opening = Answer.new()
	var problem: Dictionary = await _opening.came
	if problem:
		return problem
	var hello := {"type": "hello", "protocol": PROTOCOL, "client": program, "gzip": true}
	if _key:
		hello.key = _key
	return await ask(hello)


## Forgets everything about the seat and its game.
func _forget_seat() -> void:
	_code = ""
	_token = ""
	seat = -1
	room = {}
	_forget_game()
	chat.clear()
	_muted.clear()
	_heard = 0
	why = ""


func _forget_game() -> void:
	update = {}
	events = []
	seen = 0


func _end() -> void:
	_turn += 1
	_drop()
	status = Status.OFF


## Lets go of the connection, and answers whoever still waits for something from it.
func _drop() -> void:
	_anew = NO
	if _peer:
		_peer.close()
		_peer.poll()
		_peer = null
	var lost := _error("lost", "The connection was lost.")
	var waiting := _open.values()
	_open.clear()
	_learning.clear()
	if _opening:
		waiting.push_front(_opening)
		_opening = null
	for answer: Answer in waiting:
		answer.came.emit(lost)


static func _error(code: String, message: String) -> Dictionary:
	return {"type": "error", "code": code, "message": message}


# ---- Requests ----

## Sends a request and waits for the answer: {"type": "done"}, or what was asked for, or an error with `code` and `message`. The code is "lost"
## if the connection ended before.
func ask(request: Dictionary) -> Dictionary:
	_next += 1
	var id := _next
	if not _send(request.merged({"id": id}, true)):
		return _error("lost", "There is no connection to the server.")
	var answer := Answer.new()
	_open[id] = answer
	return await answer.came


## Sends a request without an answer. Errors come as `failed`.
func tell(request: Dictionary) -> bool:
	return _send(request)


func _send(request: Dictionary) -> bool:
	return _peer != null and _peer.get_ready_state() == WebSocketPeer.STATE_OPEN and _peer.send_text(JSON.stringify(request)) == OK


## The whole game with all hidden cards, as the engine's JSON text, or "". Only after the game.
func record() -> String:
	_record = ""
	await ask({"type": "record"})
	return _record


## Whether the server understands something that older ones do not, such as "emote". See `can` in the protocol.
func can(what: String) -> bool:
	return what in OnlineMessage.list(welcome, "can")


## Leaves out what this player writes and feels, for as long as we are in this room. They do not hear of it.
func mute(at: int, on := true) -> void:
	if on:
		_muted[_name_of(at)] = true
	else:
		_muted.erase(_name_of(at))


func is_muted(at: int) -> bool:
	return _muted.has(_name_of(at))


## No two in a room have the same one, and seats can move up before a game.
func _name_of(at: int) -> String:
	var seats: Array = room.get("seats", [])
	return seats[at].get("name", "") if at >= 0 and at < seats.size() else ""


## Between two games of a match: plays the next one with these lists, {main, sideboard} as in `update.match.next.deck`, or
## without them with the same deck as before.
func sideboard(lists := {}) -> Dictionary:
	return await ask({"type": "sideboard", "main": lists.main, "sideboard": lists.sideboard} if lists else {"type": "sideboard"})


## Which game of a match this update is about, from 1 on. 1 for a single game.
static func part_of(an_update: Dictionary) -> int:
	return an_update["match"].game if an_update.get("match") else 1


## A new key for a program that hears the players somewhere else and says who speaks, such as a bot in a voice chat, or "".
## Only for the host. A program with an older key has to go.
func voice_key() -> String:
	_voice_key = ""
	await ask({"type": "voice_key"})
	return _voice_key


## Learns these cards, as far as they are new. Ends when the server answered.
func learn(numbers: Array[int]) -> void:
	var wanted := numbers.filter(func(n: int) -> bool: return not cards.is_known(n) and not _learning.has(n))
	for n: int in wanted:
		_learning[n] = true
	while wanted:
		var part := wanted.slice(0, OnlineCards.AT_ONCE)
		var answer := await ask({"type": "cards", "cards": part})
		if answer.get("code") == "too_fast":
			await get_tree().create_timer(0.5).timeout
			continue
		wanted = wanted.slice(OnlineCards.AT_ONCE)
		for n: int in part:
			_learning.erase(n)
			# A number that the server does not know must not be asked for again and again.
			if answer.type == "done" and not cards.is_known(n):
				cards.learn({n: {"name": "", "types": [], "text": ""}})
		if answer.get("code") == "lost":
			return
	while numbers.any(func(n: int) -> bool: return _learning.has(n)):
		await get_tree().process_frame


# ---- The connection ----

func _process(delta: float) -> void:
	if not _peer:
		return
	var peer := _peer
	peer.poll()
	while peer == _peer and peer.get_available_packet_count() > 0:
		var bytes := peer.get_packet()
		_receive(OnlineMessage.read(bytes, peer.was_string_packet(), _reader))
	if peer != _peer:
		return
	var state := peer.get_ready_state()
	if state == WebSocketPeer.STATE_CLOSED:
		_lost()
		return
	# Loading a room may stop the program for a while, which is not the server's fault.
	var before := _clock
	_clock += minf(delta, 0.5)
	if _opening:
		if state == WebSocketPeer.STATE_OPEN:
			var opening := _opening
			_opening = null
			_clock = 0
			opening.came.emit({})
		elif _clock > OPENING:
			_lost()
	elif _clock > GONE:
		_lost()
	elif before <= SILENT and _clock > SILENT:
		ask({"type": "ping"})


## The connection is closed, by whomever.
func _lost() -> void:
	if not _bye and _peer.get_close_reason():
		_bye = {"code": _peer.get_close_reason(), "message": ""}
	var bye := _bye
	var code := OnlineMessage.words(bye, "code", "lost")
	var message := OnlineMessage.words(bye, "message", "The connection was lost.")
	var before := status
	_drop()
	if _leaves:
		status = Status.OFF
	elif before == Status.SEATED:
		if code in FOR_GOOD:
			_give_up(code, message)
		else:
			_come_back()
	elif before == Status.READY:
		_give_up(code, message)
	# While connecting or returning, whoever waits for the answer goes on.


func _give_up(code: String, message: String) -> void:
	why = message if message else code
	_drop()
	if code in WORTHLESS:
		seat_lost.emit()
		_token = ""
	status = Status.OFF
	ended.emit(code, why)


## Tries to get the seat back, with longer and longer waits.
func _come_back() -> void:
	status = Status.RETURNING
	var mine := _turn
	for i in tries:
		# Not everybody at once, after the server was restarted.
		await get_tree().create_timer(WAITS[mini(i, WAITS.size() - 1)] * randf_range(0.8, 1.2)).timeout
		if mine != _turn:
			return
		var answer := await _greet()
		if answer.type == "done" and mine == _turn:
			answer = await _resume()
		if answer.type == "done" or mine != _turn:
			return
		_drop()
		if answer.code not in TRY_AGAIN:
			_give_up(answer.code, answer.message)
			return
	_give_up("lost", "The server could not be reached again.")


# ---- What the server says ----

func _receive(message: Dictionary) -> void:
	if not message:
		return
	_clock = 0
	match message.type:
		"done", "error", "payment":
			_answer(message)
		"fight_foreseen":
			_answer(OnlineMessage.outcome_of(message))
		"welcome":
			if welcome and (welcome.get("server") != message.get("server") or welcome.get("cards") != message.get("cards")):
				cards.forget()
			welcome = message
		"seated":
			_sit_down(message)
		"room":
			_take_room(OnlineMessage.room_of(message))
		"update":
			if OnlineMessage.is_update(message):
				_take_update(message)
		"said":
			_hear(message)
		"emoted":
			var who := OnlineMessage.number(message, "seat", -1)
			if not is_muted(who):
				emoted.emit(who, OnlineMessage.words(message, "emote"))
		"voice":
			var level: Variant = message.get("level")
			voiced.emit(OnlineMessage.number(message, "seat", -1), clampf(level, 0, 1) if level is float or level is int else 0.0)
		"signal":
			signalled.emit(OnlineMessage.number(message, "from", -1), message.get("data"))
		"cards":
			cards.learn(OnlineMessage.part(message, "cards"))
		"record":
			_record = message.record
		"voice_key":
			_voice_key = OnlineMessage.words(message, "key")
		"bye":
			_bye = message


func _answer(message: Dictionary) -> void:
	if message.type == "error":
		message = {"type": "error", "id": message.get("id"), "code": OnlineMessage.words(message, "code", "unknown"),
			"message": OnlineMessage.words(message, "message", "The server refused this."), "problems": OnlineMessage.list(message, "problems")}
	var id := OnlineMessage.number(message, "id", -1)
	if _open.has(id):
		var answer: Answer = _open[id]
		_open.erase(id)
		answer.came.emit(message)
	elif message.type == "error":
		failed.emit(message.code, message.message)


func _sit_down(message: Dictionary) -> void:
	_code = OnlineMessage.words(message, "room", _code)
	_token = OnlineMessage.words(message, "token", _token)
	seat = OnlineMessage.number(message, "seat")
	_hears_again = true
	_told = 0
	status = Status.SEATED


func _take_room(now: Dictionary) -> void:
	if _hears_again:
		_hears_again = false
		# It may be lower than before, if the server lost its last moments.
		_heard = _told
	if now.you < 0 or now.you >= now.seats.size():
		return
	room = now
	seat = now.you
	room_changed.emit(now)


func _hear(message: Dictionary) -> void:
	var number := OnlineMessage.number(message, "number", _heard + 1)
	_told = maxi(_told, number)
	if number <= _heard:
		return
	_heard = number
	var line := {"number": number, "seat": OnlineMessage.number(message, "seat", -1), "who": OnlineMessage.words(message, "name"), "text": OnlineMessage.words(message, "text")}
	if _muted.has(line.who):
		return
	chat.append(line)
	if chat.size() > CHAT:
		chat.pop_front()
	said.emit(line.seat, line.who, line.text)


## Every update holds the whole state, and what happened since the last one. After coming back, some of that may be known
## already, or some of it is missing.
func _take_update(now: Dictionary) -> void:
	if update and now.game != update.game:
		_forget_game()
		_anew = NO
	var first: int = now.seen - now.events.size()
	# The events of the earlier games of a match are counted, but they do not come again.
	if now.get("match") and _anew != ASKED and (not update or part_of(update) != part_of(now)):
		events = []
		seen = maxi(seen, first)
	# Either the server left out old events because there are too many, or it counted those of another game. If it has
	# fewer than we do, it lost the last moments of the game. So all of it once more.
	if _anew == NO and (first > seen or now.seen < seen):
		_went_back = now.seen < seen
		_ask_anew()
		return
	if _anew == ASKED and first > 0:
		return
	now.anew = _anew != NO
	now.went_back = now.anew and _went_back
	_anew = NO
	now.events = now.events.slice(clampi(seen - first, 0, now.events.size()))
	seen = now.seen
	events.append_array(now.events)
	update = now
	update_at = Time.get_ticks_msec()
	updated.emit(now)


func _ask_anew() -> void:
	_forget_game()
	_anew = ASKED
	var answer := await ask({"type": "look"})
	if answer.type == "done" and _anew == ASKED:
		_anew = COMING
	elif answer.get("code") == "too_fast":
		_anew = NO
