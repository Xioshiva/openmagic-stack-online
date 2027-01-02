extends Checks
## The parts that need no server: reading messages, the microphone's samples, and the mouth.


func run(_arguments: PackedStringArray) -> void:
	_read_messages()
	_know_cards()
	_measure_voices()
	_move_mouths()
	_count_chat_lines()
	_show_feelings()
	_go_back_in_time()
	_keep_a_seat()
	await _turn_on_a_microphone()


func _read_messages() -> void:
	var text := '{"type": "x", "a": 7, "b": [1, 2.5, {"c": -3}], "d": null, "e": "1", "f": 1e300}'
	var plain := OnlineMessage.read(text.to_utf8_buffer(), true)
	check(plain.a is int and plain.b[0] is int and plain.b[1] is float and plain.b[2].c is int and plain.f is float, "whole numbers are ints: %s" % plain)
	check([5, 6, 7].find(plain.a) == 2 and plain.d == null and plain.e == "1", "and can be looked up")
	check(OnlineMessage.read(text.to_utf8_buffer().compress(FileAccess.COMPRESSION_GZIP), false) == plain, "gzip")
	for odd: String in ["", "[]", "{}", "{\"type\": 3}", "{\"type\": \"x\"", "\"type\"", "[".repeat(100000)]:
		check(OnlineMessage.read(odd.to_utf8_buffer(), true) == {}, "odd texts are no messages: " + odd.left(20))
	check(OnlineMessage.read(PackedByteArray([1, 2, 3, 4, 5]), false) == {}, "odd bytes are no messages")
	var deep := "{\"type\": \"x\", \"a\": %s1%s}" % ["[".repeat(200), "]".repeat(200)]
	check(OnlineMessage.read(deep.to_utf8_buffer(), true).has("a"), "deep lists")
	var record := OnlineMessage.read('{"type":"record","record":{"seed":18446744073709551615,"a":{"b":1}}}'.to_utf8_buffer(), true)
	check(record.record == '{"seed":18446744073709551615,"a":{"b":1}}', "a record keeps its large numbers: %s" % record)

	for odd: Variant in [{}, {"seats": 4, "options": []}, {"seats": [3, {}, {"kind": "player", "name": 5, "deck": "x", "stand_in": 4}, {"kind": "bot"}], "you": "a", "phase": "x"}]:
		var room := OnlineMessage.room_of(odd)
		check(room.phase == "lobby" and room.you == -1 and room.seats.all(func(s: Dictionary) -> bool: return s.has("kind")), "an odd room: %s" % odd)
	var update := func() -> Dictionary:
		return {"type": "update", "game": 1, "revision": 3, "seen": 2, "seat": 0, "names": ["A", "B"], "events": [{"event": {"type": "drew", "player": 1}}],
			"view": {"turn": 1, "step": "draw", "active": 0, "result": null, "players": [{}, {}], "hand": [], "battlefield": [], "exile": [], "stack": [], "combat": [], "looking_at": []},
			"decision": {"kind": "priority", "question": "?", "options": [{"index": 0, "text": "Pass", "choice": "pass"}]}}
	check(OnlineMessage.is_update(update.call()), "a good update")
	for path: Array in [["game"], ["names"], ["names", 0], ["events"], ["events", 0], ["events", 0, "event"], ["view"], ["view", "players"], ["view", "stack"], ["decision", "options"], ["decision", "options", 0], ["seat"]]:
		for wrong: Variant in [null, -1, "x", {}]:
			if wrong is String and path[0] == "names" and path.size() == 2:
				continue
			var one: Dictionary = update.call()
			var at: Variant = one
			for key: Variant in path.slice(0, -1):
				at = at[key]
			at[path[-1]] = wrong
			check(not OnlineMessage.is_update(one), "an odd update: %s is %s" % [path, wrong])

	var with_after := func(after: Variant) -> Array:
		var one: Dictionary = update.call()
		one.after = after
		return one.after if OnlineMessage.is_update(one) else ["refused"]
	var shown := [{"hand": [1], "next": [], "left": 5, "shown": true}, {"left": 9, "shown": false}]
	check(with_after.call(shown) == shown, "what players show after a game")
	for odd: Variant in [null, 3, [], [{}, {}], shown.slice(1), [shown[0], {"left": 9, "shown": true}], [shown[0], {"left": 9, "shown": false, "hand": ["x"]}]]:
		check(with_after.call(odd) == [], "odd cards after a game count as none: %s" % [odd])

	# Lists in a real message are never the same one.
	var standing := {"best_of": 3, "game": 1, "wins": [1, 0], "results": [{"won": 0}], "result": null, "next": {"ready": [true, false], "chooser": 1,
		"deck": {"main": [["Forest", 60], ["Bear", 0], ["Bear"], 7]}, "original": {"main": [["Forest", 60]], "sideboard": [["Bear", 2]]}, "free_cards": []}}
	var with_match := func(of_match: Variant) -> Variant:
		var one: Dictionary = update.call()
		one["match"] = of_match.duplicate(true) if of_match is Dictionary else of_match
		return one["match"] if OnlineMessage.is_update(one) else "refused"
	var read: Dictionary = with_match.call(standing)
	check(read.next.deck == {"main": [["Forest", 60]], "sideboard": []} and read.next.ready == [true, false] and read.wins == [1, 0], "a match: %s" % read)
	check(with_match.call(standing.merged({"next": null}, true)).next == null, "in the middle of a game")
	for odd: Variant in [null, 3, [], {}, standing.merged({"wins": [1]}, true), standing.merged({"game": "x"}, true)]:
		check(with_match.call(odd) == null, "an odd match counts as none: %s" % [odd])

	for one: Array in [["example.org", "ws://example.org:7777/play"], [" ws://10.0.0.5:80 ", "ws://10.0.0.5:80/play"], ["https://cards.example.org/", "wss://cards.example.org/play"],
			["wss://a.b/x/play", "wss://a.b/x/play"], ["[::1]", "ws://[::1]:7777/play"], ["http://[::1]:9", "ws://[::1]:9/play"], ["", ""]]:
		check(OnlineClient.address_of(one[0]) == one[1], "the address of %s is %s" % [one[0], OnlineClient.address_of(one[0])])


func _count_chat_lines() -> void:
	var client := OnlineClient.new()
	var said := []
	client.said.connect(func(_seat: int, _who: String, text: String) -> void: said.append(text))
	var tell := func(numbers: Array) -> void:
		client._receive({"type": "seated", "room": "A", "seat": 0, "token": "x"})
		for n: int in numbers:
			client._receive({"type": "said", "number": n, "seat": 0, "name": "Ann", "text": str(n)})
		client._receive({"type": "room"})
	tell.call([1, 2, 3])
	tell.call([2, 3, 4])
	check(said == ["1", "2", "3", "4"] and client.chat.size() == 4, "lines that come again are left out: %s" % [said])
	# A server that lost its last moments counts from there.
	tell.call([1, 2])
	client._receive({"type": "said", "number": 3, "text": "3 again"})
	check(said.slice(4) == ["3 again"], "and new ones are not: %s" % [said])
	client.free()


func _show_feelings() -> void:
	var client := OnlineClient.new()
	var shown := []
	client.emoted.connect(func(seat: int, what: String) -> void: shown.append([seat, what]))
	check(not client.can("emote"), "older servers do not say what they can")
	client._receive({"type": "welcome", "can": ["emote", 3]})
	check(client.can("emote") and not client.can("fly"), "newer ones do")
	client._receive({"type": "emoted", "seat": 1, "emote": "nice"})
	client._receive({"type": "emoted", "seat": "x", "emote": ["nice"]})
	check(shown == [[1, "nice"], [-1, ""]], "feelings: %s" % [shown])

	# Somebody muted is not heard, wherever they sit.
	var said := []
	client.said.connect(func(_seat: int, who: String, _text: String) -> void: said.append(who))
	var sit := func(names: Array) -> void:
		client._receive({"type": "room", "phase": "lobby", "you": 0, "seats": names.map(func(n: String) -> Dictionary: return {"kind": "player", "name": n})})
	var all_talk := func() -> void:
		shown.clear()
		said.clear()
		for at in client.room.seats.size():
			client._receive({"type": "emoted", "seat": at, "emote": "nice"})
			client._receive({"type": "said", "seat": at, "name": client.room.seats[at].name, "text": "x"})
	sit.call(["Ann", "Ben", "Cleo"])
	client.mute(2)
	all_talk.call()
	check(shown == [[0, "nice"], [1, "nice"]] and said == ["Ann", "Ben"] and client.chat.size() == 2, "without Cleo: %s, %s" % [shown, said])
	sit.call(["Ann", "Cleo"])
	check(client.is_muted(1) and not client.is_muted(0) and not client.is_muted(7), "who is muted")
	client.mute(1, false)
	all_talk.call()
	check(said == ["Ann", "Cleo"] and shown.size() == 2, "and with Cleo again: %s, %s" % [shown, said])
	client.free()


func _go_back_in_time() -> void:
	var client := OnlineClient.new()
	var back := []
	client.updated.connect(func(update: Dictionary) -> void: back.append([update.anew, update.went_back, update.events.size()]))
	var event := {"event": {"type": "x"}, "text": null}
	var tell := func(seen: int, events: int) -> void:
		client._take_update({"game": 1, "seen": seen, "events": range(events).map(func(_i: int) -> Dictionary: return event)})
	tell.call(3, 3)
	tell.call(5, 2)
	# The server crashed, and its game is older than what we know.
	tell.call(4, 0)
	check(back.size() == 2 and client._anew == OnlineClient.ASKED, "then the client asks for everything")
	tell.call(4, 4)
	tell.call(5, 1)
	check(back == [[false, false, 3], [false, false, 2], [true, true, 4], [false, false, 1]], "and says so: %s" % [back])
	# In a match, the events of the earlier games are counted and do not come.
	back.clear()
	var tell_of := func(number: int, seen: int, events: int) -> void:
		client._take_update({"game": 2, "match": {"game": number}, "seen": seen, "events": range(events).map(func(_i: int) -> Dictionary: return event)})
	tell_of.call(1, 10, 10)
	tell_of.call(2, 13, 3)
	check(back == [[false, false, 10], [false, false, 3]] and client.events.size() == 3, "the next game of a match: %s" % [back])
	client._forget_game()
	tell_of.call(3, 40, 5)
	check(back[-1] == [false, false, 5] and client.seen == 40 and client._anew == OnlineClient.NO, "and the first thing that somebody hears of one")
	tell_of.call(3, 50, 2)
	check(client._anew == OnlineClient.ASKED, "but within a game nothing may be missing")
	client.free()


## Only one file holds the token, and only for as long as it is worth something.
func _keep_a_seat() -> void:
	var usual := OnlineSeat.file
	OnlineSeat.file = "user://test_seat.json"
	DirAccess.remove_absolute(OnlineSeat.file)
	var client := OnlineClient.new()
	client._address = "ws://example.org:7777/play"
	OnlineSeat.follow(client)
	check(not OnlineSeat.keep(client) and OnlineSeat.kept() == {}, "without a seat there is nothing to keep")
	client._receive({"type": "seated", "room": "A", "seat": 1, "token": "secret"})
	var seats := [{"kind": "player", "name": "Ann"}, {"kind": "player", "name": "Ben"}, {"kind": "bot", "name": "Fox"}, {"kind": "free"}]
	client._receive({"type": "room", "phase": "lobby", "you": 1, "seats": seats})
	check(not FileAccess.file_exists(OnlineSeat.file), "nothing is written before a game")
	client._receive({"type": "room", "phase": "playing", "you": 1, "seats": seats})
	check(OnlineSeat.kept() == {"address": "ws://example.org:7777/play", "room": "A", "seat": 1, "token": "secret", "with": ["Ann"]}, "the seat is kept during a game, and who else is there")
	if OS.get_name() != "Windows":
		check(FileAccess.get_unix_permissions(OnlineSeat.file) == FileAccess.UNIX_READ_OWNER | FileAccess.UNIX_WRITE_OWNER, "nobody else may read it")
	OnlineSeat.keep(client, {"answers": {"a": 1}})
	OnlineSeat.keep(client)
	check(OnlineSeat.kept().get("answers") == {"a": 1}, "with what else was kept")
	client._receive({"type": "seated", "room": "B", "seat": 1, "token": "other"})
	OnlineSeat.keep(client)
	check(OnlineSeat.kept().token == "other" and not OnlineSeat.kept().has("answers"), "until it is another seat")
	client._token = "third"
	client._give_up("left", "")
	check(OnlineSeat.kept().token == "other", "leaving a room does not forget the seat in another one")
	client._token = "other"
	client.status = OnlineClient.Status.SEATED
	client._receive({"type": "room", "phase": "over", "you": 1, "seats": seats})
	check(not FileAccess.file_exists(OnlineSeat.file) and client.seat_to_keep().token == "other", "it is gone when the game is over, but the client still knows the seat")
	for code: String in ["token", "no_room", "left", "removed"]:
		client._token = "secret"
		OnlineSeat.keep(client)
		client._give_up(code, "")
		check(not FileAccess.file_exists(OnlineSeat.file) and client.seat_to_keep().is_empty(), "and after " + code)
	client._token = "secret"
	OnlineSeat.keep(client)
	client._give_up("lost", "")
	check(FileAccess.file_exists(OnlineSeat.file), "but not after a lost connection")
	for odd: String in ["", "[]", "{\"token\": 3}", "{"]:
		FileAccess.open(OnlineSeat.file, FileAccess.WRITE).store_string(odd)
		check(OnlineSeat.kept() == {}, "an odd file holds no seat: " + odd)
	OnlineSeat.forget(client)
	check(not FileAccess.file_exists(OnlineSeat.file), "and is no reason to keep it")
	OnlineSeat.file = usual
	client.free()


func _know_cards() -> void:
	var cards := OnlineCards.new()
	check(cards.missing({"hand": [{"card": 5, "under": [9]}], "stack": [{"card": null}], "x": {"y": [{"card": (1 << 28) + 7}]}, "z": [{"card": 0xfffffc1}, {"card": 0xfffffc4}]}) == [5, 9, 7], "which cards are missing")
	check(cards.missing({}, [{"event": {"type": "moved", "card": 11}}, {"event": {"type": "drew", "card": 12}}, {"event": {"type": "spell_cast"}}, 4, {"event": 3}]) == [11], "and which in events")
	check(cards.missing({}, [], [{"hand": [5, 13], "next": [14]}, {"left": 3}]) == [5, 13, 14], "and which after a game")
	cards.learn({"5": {"name": "A"}, "7": {"name": "B", "faces": [{"name": "C"}]}, "x": {}, "9": 4})
	check(cards.definition(5).name == "A" and cards.definition(7).name == "B" and cards.definition((1 << 28) + 7).name == "C", "definitions by number and face")
	check(cards.definition(0xfffffc2).power == 2 and not cards.definition(0xfffffc3).has("power") and cards.is_known(0xfffffc3) and cards.definition(1234).name == "" and not cards.is_known(9), "what has no definition")
	# Most cards of a view come again in the next one, and are not looked through again. Others are.
	var same := {"id": 1, "card": 5, "now": {"name": "A"}}
	var other := {"id": 2, "card": 20, "now": {"name": "D"}}
	check(cards.missing({"battlefield": [same]}) == [], "a known card is not missing")
	check(cards.missing({"battlefield": [same, other]}) == [20] and cards.missing({"battlefield": [same, other]}) == [20], "a new card stays missing until it is known")
	cards.learn({"20": {"name": "D"}})
	check(cards.missing({"battlefield": [same, other]}) == [], "and no longer after that")
	check(cards.missing({"battlefield": [same, {"id": 2, "card": 21, "now": {"name": "E"}}]}) == [21], "a card that became another one is missing")
	cards.forget()
	check(cards.missing({"battlefield": [same]}) == [5], "after another server everything is missing again")


## A tone of so many decibels, as the samples of both channels.
func _tone(decibels: float, seconds: float, rate := 48000) -> PackedVector2Array:
	var out := PackedVector2Array()
	out.resize(int(seconds * rate))
	var high := db_to_linear(decibels) * sqrt(2)
	for i in out.size():
		out[i] = Vector2.ONE * high * sin(TAU * 200 * i / rate)
	return out


## What the meter says while it hears this in small pieces.
func _levels(meter: VoiceMeter, samples: PackedVector2Array, piece := 800) -> Array:
	var out := []
	for i in range(0, samples.size(), piece):
		var level := meter.hear(samples.slice(i, i + piece), 48000)
		if level >= 0:
			out.append(level)
	return out


func _measure_voices() -> void:
	var meter := VoiceMeter.new()
	check(_levels(meter, _tone(-60, 2)).is_empty(), "a quiet room says nothing")
	var quiet := _levels(meter, _tone(-38, 1))
	check(quiet.size() in range(7, 10) and quiet.min() > 0, "about eight numbers a second: %s" % [quiet])
	var loud := _levels(meter, _tone(-15, 1))
	check(loud.size() in range(7, 10) and loud[-1] > quiet[-1] + 0.3 and loud.max() <= 1, "loud words are louder: %s after %s" % [loud, quiet])
	var short_gap := _levels(meter, _tone(-60, 0.2))
	check(not 0.0 in short_gap and meter.speaking, "a short gap does not end it: %s" % [short_gap])
	var end := _levels(meter, _tone(-60, 1))
	check(end.count(0.0) == 1 and end[-1] == 0.0 and not meter.speaking, "one 0 at the end: %s" % [end])
	check(_levels(meter, _tone(-200, 1)).is_empty() and _levels(meter, PackedVector2Array()).is_empty(), "silence and nothing")
	var fan := VoiceMeter.new()
	_levels(fan, _tone(-40, 20))
	check(not fan.speaking, "a fan that runs all the time is no voice")
	check(not _levels(fan, _tone(-20, 0.5)).is_empty(), "a voice is heard over it")


func _move_mouths() -> void:
	const FRAME := 1.0 / 60
	var mouth := Mouth.new(5)
	mouth.step(FRAME)
	check(mouth.open == 0 and mouth.shapes == Vector3.ZERO, "closed at the beginning")
	var seen: Array[float] = []
	var most := Vector3.ZERO
	var jump := 0.0
	for frame in 240:
		if frame % 8 == 0:
			mouth.hear(0.6)
		var before := mouth.shapes
		mouth.step(FRAME)
		jump = maxf(jump, (mouth.shapes - before).length())
		seen.append(mouth.open)
		most = most.max(mouth.shapes)
		check(mouth.open >= 0 and mouth.open <= 1 and mouth.shapes[mouth.shapes.min_axis_index()] >= 0 and mouth.shapes[mouth.shapes.max_axis_index()] <= 1, "from 0 to 1")
	check(seen.slice(0, 8).max() > 0.15, "it opens quickly: %s" % seen.slice(0, 8).max())
	check(jump < 0.3, "it does not jump: %s" % jump)
	check(most.x > 0.3 and most.y > 0.2 and most.z > 0.2, "all shapes are used: %s" % most)
	var turns := 0
	var lengths := {}
	var last := 0
	for i in range(1, seen.size() - 1):
		if seen[i] > seen[i - 1] and seen[i] >= seen[i + 1]:
			turns += 1
			lengths[i - last] = true
			last = i
	check(turns in range(12, 36) and lengths.size() > 4, "syllables of different lengths: %d in 4 seconds, %s" % [turns, lengths.keys()])
	mouth.hear(0)
	var frames := 0
	while mouth.open > 0.05 and frames < 200:
		mouth.step(FRAME)
		frames += 1
	check(frames in range(3, 30), "it closes more slowly: %d frames" % frames)
	mouth.hear(0.8)
	var talked := 0.0
	while mouth.is_talking() and talked < 5:
		mouth.step(FRAME)
		talked += FRAME
	check(absf(talked - Mouth.SILENCE) < 0.1, "nothing more to hear for a second: %s" % talked)
	for frame in 90:
		mouth.step(FRAME)
	check(mouth.open == 0 and mouth.shapes == Vector3.ZERO, "then it is closed")
	var quiet := Mouth.new(3)
	var loud := Mouth.new(3)
	var sums := Vector2.ZERO
	for frame in 300:
		quiet.hear(0.1)
		loud.hear(1)
		quiet.step(FRAME)
		loud.step(FRAME)
		sums += Vector2(quiet.open, loud.open)
	check(sums.y > sums.x * 1.4 and sums.x > 30, "loud words open it further: %s" % sums)
	mouth.hear(NAN)
	mouth.step(5)
	check(mouth.open == 0, "odd numbers are silence")
	var people: Array = [_Somebody.new(), _Somebody.new()]
	var voices := Voices.new()
	voices.people = people
	add_child(voices)
	voices.hear(1, 0.9)
	voices.hear(7, 0.9)
	for i in 5:
		voices._process(FRAME)
	check(people[1].spoken.length() > 0.05 and people[0].spoken == Vector3.ZERO and voices.is_speaking(1) and not voices.is_speaking(0), "only who speaks moves their mouth")
	voices.free()
	check(people[1].spoken == Vector3.ZERO, "the mouth closes when the game ends")


class _Somebody:
	var spoken := Vector3.ZERO


func _turn_on_a_microphone() -> void:
	var microphone := Microphone.new()
	add_child(microphone)
	await get_tree().process_frame
	check(not microphone.is_on, "off until the player turns it on")
	ProjectSettings.set_setting(Microphone.SETTING, false)
	check(not microphone.turn_on() and Microphone.SETTING in microphone.problem, "it names the setting that is missing: " + microphone.problem)
	ProjectSettings.set_setting(Microphone.SETTING, true)
	# There is no sound in this test, so there is no microphone either.
	var works := microphone.turn_on()
	check(works == microphone.is_on and works == microphone.problem.is_empty(), "it turns on or says why not: " + microphone.problem)
	microphone.queue_free()
	await get_tree().process_frame
