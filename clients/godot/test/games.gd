extends Checks
## Whole games over a server that this starts itself.

const PICK := 7

var _server := ""
var _decks := ""
## The names of the tests to run, or all of them.
var _only: PackedStringArray = []
var _port := 7800
var _running: Array[int] = []
## What the server said about the future: {payments, fights}, while a test wants to know.
var _ahead := {}


func run(arguments: PackedStringArray) -> void:
	_server = arguments[0] if arguments else ""
	_decks = arguments[1] if arguments.size() > 1 else ""
	_only = arguments.slice(2)
	_port = 7800 + OS.get_process_id() % 90
	if not check(FileAccess.file_exists(_server), "the first argument has to be the server"):
		return
	for one: Callable in [_two_play_and_one_gets_lost, _four_with_bots, _wrong_ones, _settings_and_skipping, _turns_end_when_the_player_says_so, _fights_on_the_table, _triggers_that_ask_again, _a_hand_that_was_sent_back, _a_match, _the_server_restarts, _the_table_starts_the_server]:
		if _only and not one.get_method().trim_prefix("_") in _only:
			continue
		var since := Time.get_ticks_msec()
		await one.call()
		print("  %s: %.1f s" % [one.get_method().trim_prefix("_"), (Time.get_ticks_msec() - since) / 1000.0])
	for pid in _running:
		OS.kill(pid)


# ---- Helpers ----

func _start_server(arguments: PackedStringArray, port := 0) -> int:
	if not port:
		_port += 1
	var pid := OS.create_process(_server, PackedStringArray(["--listen", "127.0.0.1:%d" % (port if port else _port), "--requests", "5000", "--per-address", "50"]) + arguments)
	_running.append(pid)
	return pid


func _here() -> String:
	return "ws://127.0.0.1:%d" % _port


func _client() -> OnlineClient:
	var out := OnlineClient.new()
	out.program = "godot test"
	add_child(out)
	return out


## Connects, and tries again while the server still starts.
func _connected() -> OnlineClient:
	var out := _client()
	for i in 100:
		if (await out.open(_here())).type == "welcome":
			return out
		await wait(0.1)
	check(false, "no connection to the server")
	return out


func _fine(answer: Dictionary, what: String) -> bool:
	return check(answer.type != "error", "%s: %s" % [what, answer.get("message", "")])


## A room with these players, all ready.
func _room(names: Array, options: Dictionary, lists: Array) -> Array[OnlineClient]:
	var out: Array[OnlineClient] = []
	for i in names.size():
		var one := await _connected()
		out.append(one)
		_fine(await one.create(names[i], options, "otter") if i == 0 else await one.join(out[0].room.room.to_lower(), names[i], "fox"), "%s takes a seat" % names[i])
		await until(func() -> bool: return not one.room.is_empty(), "the room")
		_fine(await one.ask({"type": "deck", "list": lists[i % lists.size()]}), "the deck of %s" % names[i])
		_fine(await one.ask({"type": "ready", "ready": true}), "%s is ready" % names[i])
	return out


func _begin(players: Array[OnlineClient], settings := {}) -> Array[OnlineGame]:
	var out: Array[OnlineGame] = []
	_fine(await players[0].ask({"type": "start"}), "the game starts")
	for one in players:
		if not await until(func() -> bool: return not one.update.is_empty(), "the first update"):
			return out
		await OnlineGame.prepare(one)
		var game := OnlineGame.new(one)
		game.settings = {"stops": "useful", "end_turn": false, "stop_at": Stops.none(), "auto_pay": true, "delay": 0.0}.merged(settings, true)
		out.append(game)
	return out


## Plays until this is true or the game is over: lands first, sometimes something else, and fights as planned.
func _play(game: OnlineGame, until_when := Callable()) -> void:
	await game.run()
	var step := 0
	while not game.closed and not game.is_over() and not (until_when and until_when.call()):
		if not game.my_turn_to_choose():
			if game.problem and game.client.status == OnlineClient.Status.SEATED:
				check(false, "%d cannot go on: %s" % [game.seat, game.problem])
				return
			await get_tree().process_frame
			continue
		if not check(step < 6000 and Wording.question(game) != "", "a game without an end, or no question"):
			return
		var options: Array = game.state.decision.options
		for o: Dictionary in options:
			check(o.index is int and Wording.button(game, o) != "", "an option without words")
		if game.fight.is_on():
			await _fight(game, step)
		else:
			var lands := options.filter(func(o: Dictionary) -> bool: return TableGame.choice_of(o) == "play_land")
			var wanted: Dictionary = lands[0] if lands else options[(step * PICK) % options.size()]
			if _ahead and TableGame.choice_of(wanted) == "cast":
				await _look_at_payment(game, wanted)
			await game.choose(wanted)
		# A test may have cut the line just now. The game has to go on once it is back, see above.
		var away := game.closed or game.client.status == OnlineClient.Status.RETURNING
		check(game.problem == "" or away or until_when and until_when.call(), "%d: %s" % [game.seat, game.problem])
		step += 1


func _fight(game: OnlineGame, step: int) -> void:
	game.fight.pick_rest()
	while game.fight.picked:
		var whom := game.fight.targets_of(game.fight.picked[0])
		step += 1
		game.fight.aim(whom[step % whom.size()], game.fight.picked[0])
	if _ahead and game.fight.size():
		game.foresee()
		if await until(func() -> bool: return not game.outcome.is_empty(), "how the fight would end"):
			_ahead.fights += 1
			check(game.outcome.players.all(func(one: Dictionary) -> bool: return one.life < 21 and not one.lost) and not game.outcome.unsure, "what is foreseen: %s" % game.outcome)
	await game.confirm_fight()
	if game.my_turn_to_choose() and game.fight.note:
		var ends: Array = game.state.decision.options.filter(func(o: Dictionary) -> bool: return TableGame.choice_of(o) == "done")
		await game.choose(ends[0] if ends else game.state.decision.options[0])


## What would be tapped is there, and upright.
func _look_at_payment(game: OnlineGame, option: Dictionary) -> void:
	var would := await game.payment(option.index)
	_ahead.payments += 1
	check(would and would.objects and would.objects.all(func(id: int) -> bool: return game.permanent(id) and not game.permanent(id).tapped), "what %s costs: %s" % [option.text, would])


## Lets all of them play at the same time. When one of them stops, the others may still wait for what it does next.
func _play_together(games: Array[OnlineGame], until_when := Callable()) -> void:
	var left := [games.size()]
	var stopped := [false]
	var stop := func() -> bool: return stopped[0] or until_when and until_when.call()
	for game in games:
		var one := func() -> void:
			await _play(game, stop)
			left[0] -= 1
		one.call()
	await until(func() -> bool: return left[0] == 0 or stop.call(), "the end of the game", 40)
	stopped[0] = true


## Compares what a client heard piece by piece with the whole story, which the server tells to whoever comes anew.
func _check_story(client: OnlineClient, game: OnlineGame) -> void:
	var fresh := _client()
	_fine(await fresh.come_back(client.seat_to_keep()), "coming back from another program")
	await until(func() -> bool: return not fresh.update.is_empty(), "the whole story")
	var texts := func(events: Array) -> Array: return events.map(func(e: Dictionary) -> Variant: return e.text)
	check(fresh.events.size() > 10 and texts.call(fresh.events) == texts.call(client.events), "the same events: %d and %d" % [fresh.events.size(), client.events.size()])
	await OnlineGame.prepare(fresh)
	var anew := OnlineGame.new(fresh)
	check(anew.log == game.log, "no line of the log is lost or there twice: %d and %d" % [anew.log.size(), game.log.size()])
	check(anew.tally == game.tally and anew.table_turn == game.table_turn, "the same numbers at the end")
	for one: OnlineGame in [anew, game]:
		_check_journal(one)
	check(client.status == OnlineClient.Status.OFF, "the other program is told and stays away")
	anew.close()
	fresh.queue_free()


## The journal reads the same events, and asks for the cards they name. There are no face-down cards in these games.
func _check_journal(game: OnlineGame) -> void:
	check(game.journal.lines.size() > 20 and not "face-down" in game.journal.as_text(game.with_names), "the journal knows the cards")
	for line in game.journal.lines:
		for name: String in line.cards:
			check(game.client.cards.definition(line.cards[name]).name == name, "a card in the journal: %s" % name)


func _end(players: Array[OnlineClient], games: Array[OnlineGame]) -> void:
	for game in games:
		game.close()
	for one in players:
		one.queue_free()


# ---- The tests ----

func _two_play_and_one_gets_lost() -> void:
	_start_server(["--no-data"])
	var players := await _room(["Ann [b]", "Player 1"], {"format": "open", "seats": 2, "pace_ms": 0}, [Decks.STARTER.values()[0]])
	var said := []
	players[1].said.connect(func(seat: int, who: String, text: String) -> void: said.append([seat, who, text]))
	players[0].tell({"type": "say", "text": "Hello [i]there"})
	var voices := []
	players[1].voiced.connect(func(seat: int, level: float) -> void: voices.append([seat, level]))
	players[0].tell({"type": "voice", "level": 0.5})
	await until(func() -> bool: return voices.size() == 2, "a voice, and its end", 3)
	check(voices == [[0, 0.5], [0, 0.0]], "voices: %s" % [voices])
	check(said == [[0, "Ann [b]", "Hello [i]there"]], "chat: %s" % [said])
	players[0].tell({"type": "signal", "to": 1, "data": {"x": 1}})
	var heard: Array = await players[1].signalled
	check(heard == [0, {"x": 1}], "a signal: %s" % [heard])

	check(players[1].room.seats.map(func(s: Dictionary) -> String: return s.figure) == ["otter", "fox"], "who sits there: %s" % [players[1].room.seats])

	var games := await _begin(players)
	check(games[1].seat == 1 and games[0].setup.seats.size() == 2 and not games[0].is_bot(1), "the setup: %s" % games[0].setup)
	var states := []
	players[1].status_changed.connect(func(now: OnlineClient.Status) -> void: states.append(now))
	# The line breaks without a goodbye, again and again.
	var cuts := [0]
	var cut := func() -> void:
		for i in 5:
			await until(func() -> bool: return games[1].state.revision > 15 + i * 25 or games[1].is_over(), "some moves", 30)
			if games[1].is_over():
				return
			players[1]._peer.close(-1)
			cuts[0] += 1
			await until(func() -> bool: return states.count(OnlineClient.Status.RETURNING) == cuts[0], "the client notices")
			await until(func() -> bool: return players[1].status == OnlineClient.Status.SEATED, "the way back")
	cut.call()
	await _play_together(games)
	check(cuts[0] >= 3 and states.count(OnlineClient.Status.RETURNING) == cuts[0], "the connection was lost %d times: %s" % [cuts[0], states])
	check(said.size() == 1, "the chat does not repeat itself: %s" % [said])
	for i in 2:
		check(games[i].is_over() and games[i].table_turn > 2, "the game is over for %d" % i)
		var log := "\n".join(games[i].log)
		check("Ann [b]" in log and not "Player 2" in log, "names in the log")
		check(games[i].state.view.hand.all(func(c: Dictionary) -> bool: return players[i].cards.definition(c.card).name == c.now.name), "the cards are known")
	check(games[0].state.view.result == games[1].state.view.result, "both know who won")
	await _look_back(games[0], games[1])
	var record := await players[0].record()
	check(record.begins_with("{") and JSON.parse_string(record) is Dictionary, "the record: %s" % record.left(50))
	check((await players[0].voice_key()).length() == 32 and await players[1].voice_key() == "", "only the host gets a voice key")
	for i in 2:
		await _check_story(players[i], games[i])
	_end(players, games)


## The next cards of somebody, which only they see until they show their hand.
func _look_back(ann: OnlineGame, ben: OnlineGame) -> void:
	var left: int = ann.unplayed()[0].left
	for i in mini(left, 2):
		await ann.turn_up()
	check(ann.unplayed()[0].next.size() == mini(left, 2) and ann.problem == "", "Ann sees what would have come: %s, %s" % [ann.unplayed()[0], ann.problem])
	check(not ben.unplayed()[0].has("next") and not ben.unplayed()[0].shown, "and Ben does not: %s" % ben.unplayed()[0])
	await ann.show_hand()
	await until(func() -> bool: return ben.unplayed()[0].shown, "Ann shows her cards", 5)
	check(ben.unplayed()[0].next == ann.unplayed()[0].next and ben.unplayed()[0].hand.size() == ann.state.view.hand.size(), "the same cards for both: %s" % ben.unplayed()[0])
	check((ben.unplayed()[0].hand + ben.unplayed()[0].next).all(func(n: int) -> bool: return ben.client.cards.is_known(n)), "and Ben knows them")


func _four_with_bots() -> void:
	_start_server(["--no-data"])
	var format := "open"
	var lists: Array = Decks.FIRST
	if _decks:
		format = "commander"
		lists = Array(DirAccess.get_files_at(_decks)).filter(func(f: String) -> bool: return f.begins_with("commander")).map(func(f: String) -> String: return FileAccess.get_file_as_string(_decks.path_join(f)))
	var players := await _room(["Ann", "Ben"], {"format": format, "seats": 4, "pace_ms": 0}, lists)
	for at in [2, 3]:
		_fine(await players[0].ask({"type": "bot", "seat": at, "bot": players[0].welcome.bots[0], "list": lists[at % lists.size()], "name": "Bot"}), "a bot sits down")
	var games := await _begin(players)
	var felt := []
	games[1].emoted.connect(func(at: int, what: String) -> void: felt.append([at, what]))
	for what: String in ["hello", "jump", "nice", "wow", "nice"]:
		games[0].emote(what)
	check(not games[0].can_emote(), "only a few feelings at once")
	await until(func() -> bool: return felt.size() == 3, "feelings", 3)
	check(felt == [[0, "hello"], [0, "nice"], [0, "wow"]], "feelings: %s" % [felt])
	check(games[0].setup.format == format and games[0].is_bot(3) and games[0].setup.seats[2].bot is String, "the bots are known: %s" % games[0].setup)
	# A long game, so one gives up after a while, and the other one leaves.
	await _play_together(games, func() -> bool: return games[0].table_turn > 4)
	check(games[1].table_turn >= 4 and games[0].log.size() > 50, "it goes on: turn %d, %d lines" % [games[1].table_turn, games[0].log.size()])
	await games[1].concede()
	check(games[1].state.view.players[1].lost or games[1].is_over(), "Ben gave up")
	await players[1].leave()
	check(players[1].status == OnlineClient.Status.OFF, "and left")
	await until(func() -> bool: return players[0].room.seats[1].get("left", false) or players[0].room.phase == "over", "Ann hears of it")
	if players[0].room.phase == "playing":
		check(games[0].note_about(1) == "left the game", "a note about Ben: " + games[0].note_about(1))
		games[0].let_bot_play(0, players[0].welcome.bots[0])
		await until(func() -> bool: return players[0].room.seats[0].get("stand_in") != null, "a bot plays for Ann")
		check(not games[0].my_turn_to_choose() and not games[0].is_bot(0), "she has nothing to decide")
		var before: int = games[0].state.revision
		games[0].run()
		await until(func() -> bool: return games[0].state.revision > before + 3, "the bot goes on")
		games[0].let_bot_play(0, "")
		await until(func() -> bool: return games[0].my_turn_to_choose() or games[0].is_over(), "she decides again", 20)
	_end(players, games)


func _wrong_ones() -> void:
	_start_server(["--no-data"])
	var one := await _connected()
	check((await one.join("NOROOM", "Ann")).code == "no_room" and one.status == OnlineClient.Status.READY, "a wrong code is an answer")
	var nowhere := _client()
	check((await nowhere.open("ws://127.0.0.1:1")).code == "lost" and not nowhere.is_open(), "no server")
	check((await nowhere.open("")).code == "address", "no address")
	check((await nowhere.ask({"type": "ping"})).code == "lost" and not nowhere.tell({"type": "ping"}), "no connection")
	_fine(await one.create("Ann", {"format": "open"}), "a room")
	await until(func() -> bool: return not one.room.is_empty(), "the room")
	check((await one.ask({"type": "jump"})).code == "bad_request" and (await one.ask({"type": "choose", "revision": 0, "option": 0})).code == "bad_request", "errors as answers")
	var failures := []
	one.failed.connect(func(code: String, _message: String) -> void: failures.append(code))
	one.tell({"type": "start"})
	await until(func() -> bool: return failures == ["not_ready"], "an error without an answer")
	check((await one.ask({"type": "deck", "list": "60 No Such Card"})).problems.size() > 0, "a wrong deck")
	var kept := one.seat_to_keep()
	check((await nowhere.come_back(kept.merged({"token": "x"}, true))).code == "token" and not nowhere.seat_to_keep(), "a wrong token")

	# The same seat from another program: the first one has to stay away, or they would throw each other out for ever.
	var ends := []
	one.ended.connect(func(code: String, _message: String) -> void: ends.append(code))
	_fine(await nowhere.come_back(kept), "the right token")
	await until(func() -> bool: return not ends.is_empty(), "the goodbye")
	await wait(1)
	check(ends == ["taken_over"] and one.status == OnlineClient.Status.OFF and nowhere.status == OnlineClient.Status.SEATED, "taken over: %s" % [ends])
	# And from a room that the host does not want somebody in.
	_fine(await one.open(_here()), "open again")
	_fine(await one.join(kept.room, "Ben"), "join")
	_fine(await nowhere.ask({"type": "free", "seat": 1}), "thrown out")
	await until(func() -> bool: return ends.size() == 2, "the goodbye")
	check(ends[1] == "removed" and one.why, "removed: %s, %s" % [ends, one.why])
	one.queue_free()
	nowhere.queue_free()


func _settings_and_skipping() -> void:
	_start_server(["--no-data"])
	var players := await _room(["Ann", "Ben"], {"format": "open", "seats": 2, "pace_ms": 0}, ["40 Forest\n20 Fog"])
	var stop_at := {"mine": ["upkeep", "end"], "theirs": ["draw"]}
	var games := await _begin(players, {})
	games[0].settings.stop_at = stop_at
	# Ben passes everything that the server does not answer.
	_pass_all(games[1])
	var ann := games[0]
	await ann.run()
	while TableGame.kind_of(ann.state.decision) != "priority":
		# Without a Fog she could never do anything in the turns of Ben, and nobody would ask her.
		var hand: Array = ann.state.view.hand.map(func(c: Dictionary) -> String: return c.now.name)
		var anew: Array = ann.state.decision.options.filter(func(o: Dictionary) -> bool: return TableGame.choice_of(o) == "mulligan")
		await ann.choose(anew[0] if anew and "Fog" not in hand else ann.state.decision.options[0])
	var asked := {}
	while ann.state.view.turn < 5 and ann.my_turn_to_choose():
		var view: Dictionary = ann.state.view
		asked.get_or_add("mine" if view.active == 0 else "theirs", {})[view.step] = true
		await _pass(ann)
	check(asked.get("mine", {}).has_all(["upkeep", "precombat_main", "end"]) and not asked.mine.has("draw") and asked.get("theirs", {}).has_all(["draw", "end"]) and not asked.theirs.has("upkeep"), "the server asks where the settings say: %s, with %s in hand" % [asked, ann.state.view.hand.map(func(c: Dictionary) -> String: return c.now.name)])

	# To the next turn. Stops end the way there.
	ann.settings.stop_at = Stops.none()
	while ann.state.view.active != 0 or ann.state.view.step != "precombat_main":
		await _pass(ann)
	var turn: int = ann.state.view.turn
	check(ann.can_skip(), "she can skip")
	await _play_land(ann)
	await ann.skip_to()
	check(ann.state.view.turn == turn + 1, "to the next turn: %d, %s after %d" % [ann.state.view.turn, ann.state.view.step, turn])
	while ann.state.view.active != 0 or ann.state.view.step != "precombat_main":
		await _pass(ann)
	await _play_land(ann)
	await ann.skip_to("postcombat_main")
	check(ann.state.view.active == 0 and ann.state.view.step == "postcombat_main", "to a later step: %s" % ann.state.view.step)
	ann.settings.stop_at.mine = ["end"]
	await ann.skip_to()
	check(ann.state.view.active == 0 and ann.state.view.step == "end", "not past a stop: %s" % ann.state.view.step)
	turn = ann.state.view.turn
	await ann.skip_to("", true)
	check(ann.state.view.turn == turn + 1, "past everything")

	# Everything is asked, from the next question on.
	ann.set_full_control(true)
	check(not ann.can_skip(), "no skipping with full control")
	var steps := {}
	turn = ann.state.view.turn + 1
	while ann.state.view.turn <= turn:
		if ann.state.view.turn == turn:
			steps[ann.state.view.step] = true
		await _pass(ann)
	check(steps.has_all(["upkeep", "draw", "precombat_main", "begin_combat", "end_combat", "postcombat_main", "end"]), "full control: %s" % [steps.keys()])
	ann.set_full_control(false)

	# A land that was tapped early can be taken back, and its mana is not lost without a word.
	while not (ann.state.view.active == 0 and ann.state.view.step == "precombat_main" and ann.free_mana().size() > 1):
		await _pass(ann)
	var lands := ann.free_mana().size()
	await ann.float_all()
	check(ann.state.view.players[0].mana[4] == lands and ann.free_mana().is_empty(), "all lands are tapped: %s of %d" % [ann.state.view.players[0].mana, lands])
	check(ann.my_turn_to_choose() and ann.state.can_take_back and not ann.fleeting_mana().is_empty(), "the game waits while there is mana")
	await ann.take_back()
	check(ann.state.view.players[0].mana[4] == lands - 1 and ann.free_mana().size() == 1, "one is taken back: %s" % [ann.state.view.players[0].mana])
	games[1].close()
	_end(players, games)


## With nothing but lands there is nothing to do after the first one, and the server would end the turn by itself.
func _turns_end_when_the_player_says_so() -> void:
	_start_server(["--no-data"])
	for end_turn: bool in [true, false]:
		var players := await _room(["Ann", "Ben"], {"format": "open", "seats": 2, "pace_ms": 0}, ["60 Forest"])
		var games := await _begin(players, {"end_turn": end_turn})
		_pass_all(games[1])
		var ann := games[0]
		await ann.run()
		while ann.state.view.active != 0 or ann.state.view.step != "precombat_main":
			await _pass(ann)
		for round in 3:
			var turn: int = ann.state.view.turn
			await _play_land(ann)
			var now := [ann.state.view.turn, ann.state.view.step]
			if end_turn:
				check(now == [turn, "postcombat_main"], "her turn waits for her: %s" % [now])
				await ann.skip_to()
				now = [ann.state.view.turn, ann.state.view.step]
			check(now == [turn + 2, "precombat_main"], "and then it is her turn again: %s after %d" % [now, turn])
		games[1].close()
		_end(players, games)


## The server knows nothing of what a player always answers, or that triggers go on the stack by themselves. So the client
## answers that. Ann casts all she can, and says once what she always wants.
func _triggers_that_ask_again() -> void:
	_start_server(["--no-data"])
	var counts := {}
	for way: String in ["asks", "remembers"]:
		var players := await _room(["Ann", "Ben"], {"format": "open", "seats": 2, "pace_ms": 0}, ["24 Plains\n12 Soul's Attendant\n12 Mentor of the Meek\n12 Soul Warden"])
		if players[0].welcome.get("card_set") != "all":
			print("  this server has no cards for it")
			return _end(players, [])
		var games := await _begin(players, {"order_triggers": way == "remembers"})
		_keep_casting(games[1])
		counts[way] = await _count_questions(games[0], way == "remembers")
		_end(players, games)
	check(counts.asks.get("order_triggers", 0) > 0 and not counts.remembers.has("order_triggers"), "who orders the triggers: %s" % counts)
	check(counts.asks.get("again", 0) > 5 and counts.remembers.get("again", 0) in [2, 3, 4], "how often triggers ask: %s" % counts)


func _count_questions(game: OnlineGame, remembers: bool) -> Dictionary:
	var asked := {}
	await game.run()
	# However the cards fall: until there were enough questions, or two answers and then some turns without a question.
	var enough := func() -> bool: return game.answers.all.size() > 1 and game.state.view.turn > 11 if remembers \
		else asked.has("order_triggers") and asked.get("again", 0) > 5
	while not game.is_over() and not enough.call() and game.state.view.turn < 40 and check(game.problem == "", "a game with triggers: " + game.problem):
		var kind := TableGame.kind_of(game.state.decision)
		asked[kind] = asked.get(kind, 0) + 1
		if kind == "order_triggers" and asked[kind] == 1:
			# Other settings count from the next question on.
			game.settings.order_triggers = true
			await game.run()
			check(game.my_turn_to_choose() and TableGame.kind_of(game.state.decision) == kind, "the question on the table stays")
			game.settings.order_triggers = false
		var again := game.asks_again()
		if again:
			asked.again = asked.get("again", 0) + 1
			check(game.answers.of(again.key) == "", "no trigger asks that has its answer")
			check("may " in again.text.to_lower(), "it is known what the trigger does: %s" % game.state.decision.question)
			if remembers:
				await game.always(again.ways[0])
				continue
		await _cast(game)
	return asked


func _keep_casting(game: OnlineGame) -> void:
	await game.run()
	while not game.closed and not game.is_over():
		if game.my_turn_to_choose():
			await _cast(game)
		else:
			await get_tree().process_frame


## One land stays for triggers that want mana.
func _cast(game: TableGame) -> void:
	var lands: int = game.state.view.battlefield.filter(func(c: Dictionary) -> bool: return c.now.controller == game.seat and "land" in c.now.types and not c.tapped).size()
	for o: Dictionary in game.state.decision.options:
		if TableGame.choice_of(o) in ["play_land", "auto_pay", "yes"] or lands > 1 and TableGame.choice_of(o) == "cast":
			await game.choose(o)
			return
	await _pass(game)


## Plays a land if there is one, so that the hand does not grow, and passes.
func _pass(game: TableGame) -> void:
	await _play_land(game)
	if not game.my_turn_to_choose():
		return
	for name: String in ["pass", "done", "keep"]:
		for o: Dictionary in game.state.decision.options:
			if TableGame.choice_of(o) == name:
				await game.choose(o)
				return
	await game.choose(game.state.decision.options[0])


func _play_land(game: TableGame) -> void:
	for o: Dictionary in game.state.decision.options:
		if TableGame.choice_of(o) == "play_land":
			await game.choose(o)
			return


func _pass_all(game: OnlineGame) -> void:
	await game.run()
	while not game.closed and not game.is_over():
		if game.my_turn_to_choose():
			await _pass(game)
		else:
			await get_tree().process_frame


## Attacks with several creatures, each step of it a request of its own.
func _fights_on_the_table() -> void:
	_start_server(["--no-data"])
	var players := await _room(["Ann", "Ben"], {"format": "open", "seats": 2, "pace_ms": 0}, ["26 Plains\n34 Standing Troops"])
	var games := await _begin(players)
	var most := [0, 0]
	_ahead = {"payments": 0, "fights": 0}
	for game in games:
		game.changed.connect(func(events: Array) -> void:
			# The server may be past the fight already when it tells of it.
			most[1] += events.filter(func(e: Dictionary) -> bool: return e.event.type == "blocked").size()
			most[0] = maxi(most[0], game.state.view.combat.size()))
	# Until it happened, however the cards fall.
	await _play_together(games, func() -> bool: return games[0].table_turn > 5 and most[0] > 1 and most[1] > 0)
	check(most[0] > 1 and most[1] > 0, "attackers at once, and blocks: %s" % [most])
	check(_ahead.payments > 0 and _ahead.fights > 0, "the server told what would be: %s" % _ahead)
	_ahead = {}
	_end(players, games)


## No event names its cards. So the program has to keep them for the journal, and the time of everything.
func _a_hand_that_was_sent_back() -> void:
	_start_server(["--no-data"])
	var players := await _room(["Ann", "Ben"], {"format": "open", "seats": 2, "pace_ms": 0}, [Decks.STARTER.values()[0]])
	var games := await _begin(players)
	var ann := games[0]
	for game in games:
		game.run()
	var choose := func(game: OnlineGame, what: String) -> void:
		if game.my_turn_to_choose():
			# It goes on until they are asked again, so nobody waits for it here.
			game.choose(game.state.decision.options.filter(func(o: Dictionary) -> bool: return TableGame.choice_of(o) == what)[0])
	while not ann.my_turn_to_choose():
		choose.call(games[1], "keep")
		await get_tree().process_frame
	choose.call(ann, "mulligan")
	await _play_together(games, func() -> bool: return ann.table_turn > 1)
	check(ann.journal.seen.size() >= 7, "the journal saw the first hand: %d" % ann.journal.seen.size())
	OnlineSeat.file = "user://test_seat.json"
	ann.answers.read({})
	check(OnlineSeat.keep(ann.client, ann.to_keep()), "the seat can be kept")
	var kept := OnlineSeat.kept()
	var draws := func(game: OnlineGame) -> Array: return game.journal.lines.map(func(line: Dictionary) -> String: return line.text).filter(func(text: String) -> bool: return text.begins_with("Player 1 draws"))
	var before: Array = draws.call(ann)
	var fresh := _client()
	_fine(await fresh.come_back(kept), "coming back with what was kept")
	await until(func() -> bool: return not fresh.update.is_empty(), "the whole story")
	await OnlineGame.prepare(fresh)
	var again := OnlineGame.new(fresh, kept)
	check(before and draws.call(again) == before and not "a card" in " ".join(before), "the journal names the hand again: %s" % [draws.call(again)])
	check(again.journal.lines[0].at > 0 and again.journal.seen == ann.journal.seen, "and knows the time")
	for other: Dictionary in [{}, kept.merged({"game": 7}, true), kept.merged({"events": fresh.seen + 1}, true), kept.merged({"seen": []}, true)]:
		var poor := OnlineGame.new(fresh, other)
		check(poor.journal.seen.size() < ann.journal.seen.size() and " ".join(draws.call(poor)) != " ".join(before), "takes this for the same game: %s" % [other.keys()])
		poor.close()
	again.close()
	fresh.queue_free()
	OnlineSeat.forget(fresh)
	_end(players, games)


## Each game of a match is an OnlineGame of its own. Between them, the players choose their decks.
func _a_match() -> void:
	_start_server(["--no-data"])
	var options := {"format": "open", "seats": 2, "pace_ms": 0, "best_of": 3, "clock": {"free_s": 600}}
	var players := await _room(["Ann", "Ben"], options, [Decks.STARTER.values()[0] + "\n\nSideboard\n5 Forest"])
	check(players[1].room.options.best_of == 3, "the length of the match: %s" % players[1].room.options)
	var games := await _begin(players)
	check((await players[0].sideboard()).get("code") == "illegal", "not during a game")
	await _play_together(games, func() -> bool: return games[0].table_turn > 2)
	await games[0].concede()
	await until(func() -> bool: return games.all(func(g: OnlineGame) -> bool: return g.is_over() and g.standing().next != null), "the end of the first game")
	check(not games[1].is_match_over() and games[1].standing().wins == [0, 1] and not games[1].my_turn_to_choose(), "it stands at %s" % [games[1].standing().wins])
	check(games[0].clock().beside > 100, "there is a time limit: %s" % games[0].clock())
	check(games[0].time_limit() == {"free": 600.0, "reserve": 0.0}, "and everybody has the same at first: %s" % games[0].time_limit())
	await _check_story(players[0], games[0])
	# Who came anew has the seat now.
	_fine(await players[0].come_back(players[0].seat_to_keep()), "back again")
	await until(func() -> bool: return not players[0].update.is_empty(), "the last game once more")

	var next: Dictionary = players[0].update["match"].next
	var side: Array = next.deck.sideboard.duplicate(true)
	check((await players[0].sideboard({"main": next.deck.main, "sideboard": []})).get("code") == "illegal", "no card may be lost")
	_fine(await players[0].sideboard({"main": next.deck.main + side, "sideboard": []}), "another deck")
	await until(func() -> bool: return games[1].standing().next.ready == [true, false], "Ben sees that Ann is ready")
	check(games[1].is_over() and games[1].standing().next.deck.sideboard == side, "and not what she did")
	_fine(await players[1].sideboard(), "the same deck")
	await until(func() -> bool: return players.all(func(p: OnlineClient) -> bool: return OnlineClient.part_of(p.update) == 2), "the second game")
	check(games.all(func(g: OnlineGame) -> bool: return g.is_over() and g.part == 1), "the old one stays as it was")
	for i in 2:
		games[i].close()
		await OnlineGame.prepare(players[i])
		games[i] = OnlineGame.new(players[i])
		games[i].settings = {"stops": "useful", "end_turn": false, "stop_at": Stops.none(), "auto_pay": true, "delay": 0.0}
		check(games[i].part == 2 and games[i].log.size() < 20 and not games[i].is_over() and games[i].clock().beside == -1, "a new table for %d" % i)
	check(TableGame.kind_of(players[0].update.decision) == "first_turn", "who lost chooses who begins")
	# The line breaks, and nothing is missing.
	var cut := func() -> void:
		await until(func() -> bool: return games[1].state.revision > players[1].seen or games[1].table_turn > 1, "some moves", 30)
		players[1]._peer.close(-1)
	cut.call()
	await _play_together(games, func() -> bool: return games[0].table_turn > 3)
	await until(func() -> bool: return players[1].status == OnlineClient.Status.SEATED, "the way back")
	await games[0].concede()
	await until(func() -> bool: return games.all(func(g: OnlineGame) -> bool: return g.is_match_over()), "the end of the match")
	check(games[0].standing().result == {"won": 1} and games[0].standing().next == null, "Ben won it: %s" % games[0].standing())
	for i in 2:
		await _check_story(players[i], games[i])
	_end(players, games)


func _the_server_restarts() -> void:
	var folder := OS.get_cache_dir().path_join("online-test-%d" % OS.get_process_id())
	DirAccess.make_dir_recursive_absolute(folder)
	var pid := _start_server(["--data", folder])
	var players := await _room(["Ann", "Ben"], {"format": "open", "seats": 2, "pace_ms": 0}, [Decks.STARTER.values()[1]])
	var games := await _begin(players)
	await _play_together(games, func() -> bool: return games.any(func(g: OnlineGame) -> bool: return g.state.revision > 40))
	# It says goodbye and saves.
	var before: int = players[0].update.revision
	OS.execute("kill", ["-TERM", str(pid)])
	await until(func() -> bool: return players.all(func(p: OnlineClient) -> bool: return p.status == OnlineClient.Status.RETURNING), "the goodbye")
	check("lost" in games[0].problem, "the player hears of it: " + games[0].problem)
	await until(func() -> bool: return not OS.is_process_running(pid), "the end of the server")
	pid = _start_server(["--data", folder], _port)
	await until(func() -> bool: return players.all(func(p: OnlineClient) -> bool: return p.status == OnlineClient.Status.SEATED), "the way back")
	await until(func() -> bool: return games.all(func(g: OnlineGame) -> bool: return g.problem == ""), "the game goes on")
	check(players[0].update.revision >= before, "nothing is lost")
	await _play_together(games, func() -> bool: return games.any(func(g: OnlineGame) -> bool: return g.state.revision > before + 30))
	check(games[0].log.count("--- Turn 1: %s ---" % games[0].state.names[games[0].state.view.active]) + games[0].log.count("--- Turn 1: %s ---" % games[0].state.names[1 - games[0].state.view.active]) == 2 or games[0].table_turn < 2, "turns are there once")
	# A crash takes the last moments with it. Then the log begins anew.
	OS.kill(pid)
	await until(func() -> bool: return not OS.is_process_running(pid), "the crash")
	_start_server(["--data", folder], _port)
	await until(func() -> bool: return players.all(func(p: OnlineClient) -> bool: return p.status == OnlineClient.Status.SEATED), "the way back after a crash")
	await until(func() -> bool: return games.all(func(g: OnlineGame) -> bool: return g.problem == "" and g.state.revision == players[g.seat].update.get("revision")), "the game goes on")
	await _play_together(games)
	for i in 2:
		check(games[i].is_over(), "the game is played to its end")
		check(games[i].journal.lines[0].at > 0, "the journal keeps the time of what was told once more")
		await _check_story(players[i], games[i])
	_end(players, games)
	for file in DirAccess.get_files_at(folder):
		DirAccess.remove_absolute(folder.path_join(file))
	DirAccess.remove_absolute(folder)


## As the 3D table does it when its player hosts a game.
func _the_table_starts_the_server() -> void:
	var folder := "user://test-home-%d" % OS.get_process_id()
	var usual := [HomeServer.folders, HomeServer.rooms, HomeServer.ports, OnlineSeat.file, DiscordNote.file]
	HomeServer.folders = ["/nowhere"]
	HomeServer.rooms = folder.path_join("rooms")
	OnlineSeat.file = folder.path_join("seat.json")
	DiscordNote.file = folder.path_join("bot").path_join("room.txt")
	DirAccess.make_dir_recursive_absolute(folder)
	_port += 2
	HomeServer.ports = [_port - 1, _port]
	var home := HomeServer.new()
	home.listens = "127.0.0.1"
	add_child(home)
	check((await home.start()).type == "error" and not home.is_running(), "without the program there is none")
	HomeServer.folders = [_server.get_base_dir()]
	# Something else has the first port.
	var other := TCPServer.new()
	other.listen(_port - 1, "127.0.0.1")
	var answer := await home.start()
	other.stop()
	if not check(answer.get("address") == "127.0.0.1:%d" % _port and home.is_running(), "it takes the next port: %s" % answer):
		return
	var ann := _client()
	OnlineSeat.follow(ann)
	DiscordNote.follow(ann)
	home.follow(ann)
	await ann.open(answer.address)
	await ann.create("Ann", {"format": "open", "seats": 2, "pace_ms": 0})
	await until(func() -> bool: return not ann.room.is_empty(), "the room")
	check(home.has(ann) and home.guests.is_empty() and get_tree().auto_accept_quit, "nobody else is there")
	var ben := await _connected()
	await ben.join(ann.room.room, "Ben")
	await until(func() -> bool: return home.guests == ["Ben"], "a guest")
	check(not get_tree().auto_accept_quit, "the window does not close without a question now")
	check(await DiscordNote.show_room(ann) and DiscordNote.key_for(ann) != "", "the bot of the host gets a key")
	check(FileAccess.get_file_as_string(DiscordNote.file) == "Server: ws://%s/play\nRoom: %s\nKey: %s\n" % [answer.address, ann.room.room, DiscordNote.key_for(ann)], "with the room")
	for one: OnlineClient in [ann, ben]:
		await one.ask({"type": "deck", "list": Decks.STARTER.values()[1]})
		await one.ask({"type": "ready", "ready": true})
	_fine(await ann.ask({"type": "start"}), "the game begins")
	await until(func() -> bool: return OnlineSeat.kept().get("home") == true, "the way back says where the server is")
	# The table is closed, and opened again.
	ann.close()
	home.stop()
	check(await home.ended() and home.guests.is_empty() and get_tree().auto_accept_quit, "the server ends")
	check(not FileAccess.file_exists(DiscordNote.file), "and its key with it")
	answer = await home.start(_port, true)
	_fine(answer, "it starts again")
	_fine(await ann.come_back(OnlineSeat.kept()), "the game is there again")
	await until(func() -> bool: return ben.status == OnlineClient.Status.SEATED and home.guests == ["Ben"], "Ben comes back alone")
	await ben.leave()
	await until(func() -> bool: return home.guests.is_empty(), "Ben leaves")
	await ann.leave()
	check(not home.is_running() and await home.ended(), "without anybody, no server runs")
	for one: OnlineClient in [ann, ben]:
		one.queue_free()
	home.queue_free()
	for inner: String in [folder.path_join("rooms"), folder]:
		for file in DirAccess.get_files_at(inner):
			DirAccess.remove_absolute(inner.path_join(file))
		for empty in DirAccess.get_directories_at(inner):
			DirAccess.remove_absolute(inner.path_join(empty))
	DirAccess.remove_absolute(folder)
	HomeServer.folders = usual[0]
	HomeServer.rooms = usual[1]
	HomeServer.ports = usual[2]
	OnlineSeat.file = usual[3]
	DiscordNote.file = usual[4]
