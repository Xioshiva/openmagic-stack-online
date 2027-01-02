class_name OnlineGame
extends TableGame
## A game on a server, with the same outside as TableGame, so that everything that shows one can show the other. The server
## has the rules, the bots and the saves, and passes for the player as their settings say. What comes from it is shown
## here one after the other, with the same pauses, so that the others can be followed.
##
## It extends TableGame instead of sharing a base class with it, because then the table stays as it is: everything that
## TableGame tells about a game and plans in it works on `state`, whoever fills that. Only what asks the engine is new.

## How often changed settings are looked for while the others play, in milliseconds.
const LOOK_AGAIN := 200
## With this many updates waiting, there are no more pauses.
const FAR_BEHIND := 6
const MOST_CARDS := 200000
## The marks for stops that stand for two steps, see Stops.SHARES.
const SHARED := {"combat_damage": "first_strike_damage", "end": "cleanup"}

var client: OnlineClient
## Which game of the room this is, and which one of a match. The next one of a match is another OnlineGame.
var number := 0
var part := 1

## Updates that nobody has seen yet.
var _news: Array[Dictionary] = []
## Requests without an answer.
var _asking := 0
## The server took a request, and what came of it is in the next update.
var _settled := true
## The settings that the server knows.
var _wished := {}
var _wished_at := 0
## Nothing is shown before `run`, because the table may still be set.
var _begun := false
## The question that the player has to answer. Changed settings count from the next one on.
var _asked: Variant = null


## Takes the place of the RulesEngine for TableGame: it answers with what the server sent.
class Mailbox:
	var problem := ""
	var update := {}
	var cards: OnlineCards
	## How many cards the server has.
	var many := 0

	func handle(_seat: int, _request: Dictionary) -> Dictionary:
		return update

	## The server saves the game.
	func record() -> String:
		return ""

	## For the CardBook of the journal, which asks for a card by its name. Here that is its number.
	func card_names() -> PackedStringArray:
		var out := PackedStringArray()
		out.resize(many)
		for i in many:
			out[i] = str(i)
		return out

	func card(name: String) -> Dictionary:
		return cards.definition(name.to_int())


## Learns the cards that the journal and the table need at once. Wait for this before making an OnlineGame.
static func prepare(with_client: OnlineClient) -> void:
	await with_client.learn(with_client.cards.missing(with_client.update.view, with_client.events, with_client.update.after))


## The client needs to have an `update` of a game already, see `prepare`. `kept` is what `to_keep` once said, if the
## program was closed since then. What is about another game is left out.
func _init(with_client: OnlineClient, kept := {}) -> void:
	client = with_client
	seat = client.seat
	number = client.update.game
	part = OnlineClient.part_of(client.update)
	_seen = client.seen - client.events.size()
	var post := Mailbox.new()
	post.cards = client.cards
	post.many = clampi(OnlineMessage.number(client.welcome, "cards"), 0, MOST_CARDS)
	# With everything that happened before, for the log.
	post.update = client.update.merged({"events": client.events}, true)
	var same: bool = kept.get("game") == number and kept.get("part", 1) == part
	var times: Variant = kept.get("times") if same else null
	# After a crash of the server, the same number may be another card.
	var seen: Variant = JSON.to_native(kept.seen) if same and kept.has("seen") and OnlineMessage.number(kept, "events") <= client.seen else null
	# Without them nobody knows any more when that was, unless the game has just begun.
	super(post, setup_of(client), times if times is Array and times else null if client.update.view.turn == 0 else [], seen)
	if same and kept.get("answers") is Dictionary:
		answers.read(kept.answers)
	if same:
		highlights.read(kept.get("biggest"))
	client.updated.connect(_on_updated)
	client.room_changed.connect(_on_room_changed)
	client.status_changed.connect(_on_status_changed)
	client.emoted.connect(_hear)


## What TableGame calls a setup: the format, and name and bot of every seat.
static func setup_of(with_client: OnlineClient) -> Dictionary:
	var seats := []
	for i: int in with_client.update.names.size():
		var about: Dictionary = with_client.room.seats[i] if i < with_client.room.get("seats", []).size() else {}
		seats.append({"name": with_client.update.names[i], "bot": about.get("bot")})
	return {"format": with_client.room.get("options", {}).get("format", ""), "seats": seats}


## What the server does not know of this game and the player should have again, for OnlineSeat.keep.
func to_keep() -> Dictionary:
	var others: Array = client.room.seats.filter(func(one: Dictionary) -> bool: return one.kind == "player").map(func(one: Dictionary) -> String: return one.name)
	others.erase(state.names[seat])
	return {"with": others, "game": number, "part": part, "times": journal.times, "answers": answers.all, "seen": JSON.from_native(journal.seen), "events": client.seen, "biggest": highlights.biggest}


# ---- Asking the server ----

## Sends a request. What comes of it is in an update that `run` shows. So this returns nothing of interest.
func ask(request: Dictionary, tell := true) -> bool:
	if request.type == "look":
		return super(request, tell)
	problem = _trouble()
	_asked = null
	_send(request.duplicate())
	return false


func _send(request: Dictionary) -> void:
	_tell_settings()
	var sent := request.merged({"game": number}) if request.has("revision") else request
	_asking += 1
	while not closed:
		var answer := await client.ask(sent)
		if answer.type == "done":
			_settled = false
			break
		if answer.code == "lost" and await _is_still_asked(sent):
			continue
		if answer.code == "too_fast":
			await client.get_tree().create_timer(0.3).timeout
			continue
		if answer.code == "stale":
			# The game went on in the same moment, and what came of that may be here already.
			if client.update.revision == sent.get("revision"):
				client.look()
				_settled = false
		elif answer.code != "lost":
			problem = answer.message
		break
	_asking -= 1


## After a lost connection: whether the game still waits for this answer, so that it can be sent again.
func _is_still_asked(request: Dictionary) -> bool:
	while not closed and client.status == OnlineClient.Status.RETURNING:
		await client.status_changed
	if closed or not client.is_open():
		return false
	# The first update tells how the game stands.
	await client.updated
	return not closed and is_about_this(client.update) and client.update.revision == request.get("revision")


## Chooses this and shows what comes of it, without the usual pauses. Returns whether that went well.
func _take(option: Dictionary) -> bool:
	running = true
	ask({"type": "choose", "revision": state.revision, "option": option.index})
	while not closed and client.is_open() and _is_on_its_way():
		if _news:
			await _show_next(false)
		else:
			await client.get_tree().process_frame
	running = false
	return not problem and not closed and client.is_open()


func _is_on_its_way() -> bool:
	return _asking > 0 or not _settled or not _news.is_empty()


## What the server may answer for the player, the same as `auto_choice` does on the own computer.
func wishes() -> Dictionary:
	var stop_at := {}
	var all := stops_now()
	for whose_turn: String in all:
		stop_at[whose_turn] = all[whose_turn].duplicate()
		for step: String in SHARED:
			if step in stop_at[whose_turn]:
				stop_at[whose_turn].append(SHARED[step])
	var on_the_way := not skip.is_empty() and _way_to_skip() != "past"
	return {"type": "prefs", "stops": settings.stops, "stop_at": stop_at, "full_control": full_control, "auto_pay": settings.auto_pay,
		"skip": {"turn": skip.turn, "step": skip.step if skip.step else null, "whatever_happens": skip.get("whatever_happens", false)} if on_the_way else null}


## The server says what it would tap. Older ones do not know the question.
func payment(option: int) -> Dictionary:
	if not client.can("payment"):
		return {}
	var out := _payment_in(await client.ask(_payment_request(option).merged({"game": number})))
	return out if out.get("objects", []).all(func(id: Variant) -> bool: return id is int) else {}


## Older servers pass no feelings on.
func has_emotes() -> bool:
	return client.can("emote")


## The server tells everybody, also this player. Its bots never answer.
func emote(what: String) -> void:
	if has_emotes() and Emotes.WORDS.has(what) and _feelings.take():
		client.ask({"type": "emote", "emote": what})


func is_muted(at: int) -> bool:
	return client.is_muted(at)


func mute(at: int, on: bool) -> void:
	client.mute(at, on)


## Everybody shows their own cards. Those of a bot can be asked for by anybody in the room.
func _after(what: String, at: int) -> void:
	ask({"type": what} if at == seat else {"type": what, "seat": at})
	await run()


func _tell_settings() -> void:
	_wished_at = Time.get_ticks_msec()
	var now := wishes()
	if now != _wished and client.tell(now):
		_wished = now


# ---- Following the server ----

## Whether an update belongs to this game, and not to the next one of the match or the room.
func is_about_this(update: Dictionary) -> bool:
	return update.game == number and OnlineClient.part_of(update) == part


## Where the match stands: {best_of, game, wins, results, result, next}, or nothing in a single game. Between two games,
## `next` has {ready, chooser, deck, original, free_cards}, and `client.sideboard` chooses the deck.
func standing() -> Dictionary:
	return state["match"] if state.get("match") else {}


## Whether no other game of a match follows either.
func is_match_over() -> bool:
	return is_over() and (not standing() or standing().result != null)


func _on_updated(update: Dictionary) -> void:
	if not is_about_this(update):
		return
	_settled = true
	update.wanted = client.cards.missing(update.view, update.events, update.after)
	client.learn(update.wanted)
	if update.anew:
		_begin_anew(update.went_back)
		_news.clear()
	# Nothing new, such as after coming back. What the player plans stays.
	if _begun and not running and not update.anew and update.events.is_empty() and update.revision == state.revision and not update.wanted:
		_show(update)
		return
	_news.append(update)
	if _begun and not running:
		run()


## The server tells everything from the beginning.
func _begin_anew(went_back: bool) -> void:
	log.clear()
	# It keeps the times of what is told once more.
	var times := journal.times.filter(func(one: Array) -> bool: return one[0] <= client.seen)
	journal = Journal.new(engine, times, {} if went_back else journal.seen)
	_seen = client.seen - client.events.size()
	table_turn = 0
	_had_turn.clear()
	for one in tally:
		one.merge({"spells": 0, "damage": 0, "mulligans": 0, "out": ""}, true)
	highlights.begin_anew()


func _on_room_changed(_room: Dictionary) -> void:
	# Who is there and whether a bot plays for somebody.
	if _begun and not running:
		if state.decision != null and _is_played_by_bot(seat):
			run()
		else:
			changed.emit([])


func _on_status_changed(now: OnlineClient.Status) -> void:
	problem = _trouble()
	if now == OnlineClient.Status.SEATED:
		# The server may have gone back to a moment before it heard of them.
		_wished = {}
	changed.emit([])


## What is wrong with the connection, or "".
func _trouble() -> String:
	match client.status:
		OnlineClient.Status.RETURNING:
			return "The connection was lost. Trying to get it back…"
		OnlineClient.Status.OFF:
			return client.why if client.why else "You are not connected any more."
	return ""


func _show(update: Dictionary) -> bool:
	(engine as Mailbox).update = update
	var visible := super.ask({"type": "look"}, false)
	problem = _trouble()
	_know_trigger()
	# All the log is new then, but nothing of it happened now.
	if not update.anew:
		changed.emit(update.events)
	return visible


## The server passes for the player, so a trigger can be gone from the stack before anybody here saw it there. When it asks
## something, the words on its card tell what it does.
func _know_trigger() -> void:
	if state.decision == null or not details_of(state.decision).get("triggered", false):
		return
	var source: Variant = details_of(state.decision).get("source")
	if answers.about(state.decision, state.view, whose()).get("text", "") or not source is int:
		return
	var card := _card_of(source)
	var lines := Array(OnlineMessage.words(card, "text").split("\n"))
	var fitting := lines.filter(func(line: String) -> bool: return " may " in line)
	if card.get("name"):
		answers.follow([{"id": -2, "source": source, "name": card.name, "text": fitting[0] if fitting.size() == 1 else "\n".join(lines)}], state.view.stack)


## The definition of what this object is, or was before it went elsewhere.
func _card_of(id: int) -> Dictionary:
	var number: Variant = permanent(id).get("card")
	for i in range(client.events.size() - 1, -1, -1):
		if number is int:
			break
		var about: Dictionary = client.events[i].event
		if id in [about.get("old"), about.get("new"), about.get("token")]:
			number = about.get("card")
	return client.cards.definition(number) if number is int else {}


func _show_next(with_pause := true) -> void:
	var next := _news[0]
	# Cards are drawn once, so their definitions have to be here first.
	await client.learn(next.wanted)
	# Somebody else may have shown it, or the server began anew.
	if closed or not _news or not is_same(_news[0], next):
		return
	_news.pop_front()
	var visible := _show(next)
	if with_pause:
		await _pause(_patience() if visible else 0.0)
		hold = 0


## How long to wait after something visible. Shorter the more there is to catch up with, and if our own time runs.
func _patience() -> float:
	if _news.size() >= FAR_BEHIND:
		return 0
	var ours: bool = clock().get("seat", -1) == seat
	return _pace() / (1 + _news.size()) * (0.3 if ours else 1.0)


## Goes on until the player has to decide or the game is over.
func run() -> void:
	_begun = true
	if running:
		return
	running = true
	_tell_settings()
	while not closed and client.is_open():
		if _news:
			await _show_next()
		elif _asking or not _settled:
			await client.get_tree().process_frame
		elif is_over() or problem and client.status == OnlineClient.Status.SEATED:
			break
		elif state.decision != null and not _is_played_by_bot(seat):
			# The server asks less often than that, but it did not know the settings at the first question, and it knows
			# nothing of what the player always answers to triggered abilities.
			var option: Variant = auto_choice() if state.decision != _asked else null
			if option == null:
				_asked = state.decision
				break
			ask({"type": "choose", "revision": state.revision, "option": option.index})
		else:
			_asked = null
			if Time.get_ticks_msec() - _wished_at > LOOK_AGAIN:
				_tell_settings()
			await client.get_tree().process_frame
	running = false
	if not closed:
		changed.emit([])


func my_turn_to_choose() -> bool:
	return not closed and super() and not _is_on_its_way() and not _is_played_by_bot(seat) and not is_over()


func set_full_control(on: bool) -> void:
	super(on)
	_tell_settings()


func concede() -> void:
	await super()
	# `run` may be going on already, and waits for the others.
	while _is_on_its_way() and not closed and client.is_open():
		await client.get_tree().process_frame


func close() -> void:
	super()
	for one: Array in [[client.updated, _on_updated], [client.room_changed, _on_room_changed], [client.status_changed, _on_status_changed], [client.emoted, _hear]]:
		if (one[0] as Signal).is_connected(one[1]):
			(one[0] as Signal).disconnect(one[1])


# ---- What takes several requests ----

## The same as in TableGame, but every choice has to wait for what came of the one before.
func confirm_fight() -> void:
	var plan := fight
	if not plan.is_on():
		return
	var hard_to_block := _blocked_by_too_few()
	if hard_to_block:
		plan.note = Wording.needs_more(self, hard_to_block)
		changed.emit([])
		return
	var kind := plan.kind
	var me := whose()
	var steps := plan.steps()
	if steps or _way_to_skip() == "there":
		skip = {}
	var left_out: Array[int] = []
	var used: Array[int] = []
	for step: Array in steps:
		var ways: Array = state.decision.options.filter(func(o: Dictionary) -> bool: return object_of(o) == step[0] and aim_of(o) == step[1]) \
			if _still_asks(kind, me) else []
		if ways.is_empty():
			left_out.append(step[0])
			continue
		if not await _take(ways[0]):
			break
		used.append(step[0])
	if not problem and not closed and _still_asks(kind, me):
		var done: Variant = _find(state.decision.options, "done")
		var again: Array = used.filter(func(id: int) -> bool: return state.decision.options.any(func(o: Dictionary) -> bool: return object_of(o) == id))
		if done != null and left_out.is_empty() and again.is_empty():
			ask({"type": "choose", "revision": state.revision, "option": done.index})
		else:
			fight.note = Wording.unfinished(self, left_out, again)
	await run()


## The answer takes a moment. Until then, and with an older server, nothing is foreseen.
func _ask_outcome(request: Dictionary) -> void:
	if not client.can("foresee_fight"):
		return
	var about := _foreseen
	var answer := await client.ask(request.merged({"game": number}))
	if answer.type == "fight_foreseen" and not closed and is_same(about, _foreseen):
		outcome = answer
		changed.emit([])


func float_all() -> void:
	var some := false
	while true:
		var single: Array = free_mana().values().filter(func(ways: Array) -> bool: return ways.size() == 1)
		if single.is_empty():
			break
		skip = {}
		some = true
		if not await _take(single[0][0]):
			break
		_tapped = true
	if some:
		await run()


# ---- About the others ----

## Everyone's names instead of "Player 1", and no numbers behind cards. All at once, because somebody may call themselves
## "Player 1" here.
func with_names(text: String) -> String:
	var finder := RegEx.create_from_string("\\bPlayer (\\d)\\b| #\\d+")
	var out := ""
	var from := 0
	for found in finder.search_all(text):
		var at := found.get_string(1).to_int()
		out += text.substr(from, found.get_start() - from)
		if at > 0:
			out += state.names[at - 1] if at <= state.names.size() else found.get_string()
		from = found.get_end()
	return out + text.substr(from)


## What the others should know about whoever sits there, for beside their name, or "".
func note_about(at: int) -> String:
	var who := _seat_in_room(at)
	if who.get("left", false):
		return "left the game"
	if who.get("stand_in") != null:
		return "a bot plays for them"
	return "not connected" if who.get("kind") == "player" and not who.get("connected", true) else ""


## Lets a bot decide for this seat from now on, or not any more with "". The server tells who may do that.
func let_bot_play(at: int, bot: String) -> void:
	var answer := await client.ask({"type": "stand_in", "seat": at, "bot": bot if bot else null})
	if answer.type == "error" and not closed:
		problem = answer.message
		changed.emit([])


func _is_played_by_bot(at: int) -> bool:
	return _seat_in_room(at).get("stand_in") != null


## Only while the game goes on are the seats of the room those of the game.
func _seat_in_room(at: int) -> Dictionary:
	var seats: Array = client.room.get("seats", [])
	return seats[at] if client.room.get("phase") == "playing" and client.room.get("game") == number and at < seats.size() else {}


## What is left of everybody's time now: {seat, free, reserve}, in seconds, or nothing without a limit. `seat` is whose
## time runs, or -1, `free` is for this decision, and `reserve` for the whole game, by seat. Between two games of a match,
## `beside` is what is left for choosing a deck, and otherwise -1.
func clock() -> Dictionary:
	var told := OnlineMessage.part(client.update, "clock")
	if not told:
		return {}
	var on := OnlineMessage.number(told, "seat", -1)
	var gone := Time.get_ticks_msec() - client.update_at if on >= 0 else 0
	var free := OnlineMessage.number(told, "free_ms")
	var reserve := OnlineMessage.list(told, "reserve_ms").map(func(ms: Variant) -> float: return ms / 1000.0 if ms is int else 0.0)
	if on >= 0 and on < reserve.size():
		reserve[on] = maxf(0, reserve[on] - maxf(0, gone - free) / 1000.0)
	var beside := OnlineMessage.number(told, "sideboard_ms", -1)
	if beside >= 0:
		beside = maxi(0, beside - (Time.get_ticks_msec() - client.update_at))
	return {"seat": on, "free": maxf(0, free - gone) / 1000.0, "reserve": reserve, "beside": beside / 1000.0 if beside >= 0 else -1.0}


## The time that everybody has at first, in seconds: {free: for each decision, reserve: for the whole game}, or nothing
## without a limit.
func time_limit() -> Dictionary:
	return limit_of(client.room)


## The time limit that is set in this room.
static func limit_of(room: Dictionary) -> Dictionary:
	var limit := OnlineMessage.part(OnlineMessage.part(room, "options"), "clock")
	return {"free": float(OnlineMessage.number(limit, "free_s")), "reserve": float(OnlineMessage.number(limit, "reserve_s"))} if limit else {}
