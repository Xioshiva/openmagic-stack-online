extends Checks
## The parts that need no server: reading messages, the microphone's samples, and the mouth.


func run(_arguments: PackedStringArray) -> void:
	_read_messages()
	_know_cards()
	_measure_voices()
	_move_mouths()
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

	for one: Array in [["example.org", "ws://example.org:7777/play"], [" ws://10.0.0.5:80 ", "ws://10.0.0.5:80/play"], ["https://cards.example.org/", "wss://cards.example.org/play"],
			["wss://a.b/x/play", "wss://a.b/x/play"], ["[::1]", "ws://[::1]:7777/play"], ["http://[::1]:9", "ws://[::1]:9/play"], ["", ""]]:
		check(OnlineClient.address_of(one[0]) == one[1], "the address of %s is %s" % [one[0], OnlineClient.address_of(one[0])])
	check(OnlineClient._told_before([1, 2, 3], [2, 3, 4]) == 2 and OnlineClient._told_before([1, 2], [3]) == 0 and OnlineClient._told_before([], [3]) == 0, "chat lines that come again")


func _know_cards() -> void:
	var cards := OnlineCards.new()
	check(cards.missing({"hand": [{"card": 5, "under": [9]}], "stack": [{"card": null}], "x": {"y": [{"card": (1 << 28) + 7}]}, "z": [{"card": 0xffffff3}]}) == [5, 9, 7], "which cards are missing")
	check(cards.missing({}, [{"event": {"type": "moved", "card": 11}}, {"event": {"type": "drew", "card": 12}}, {"event": {"type": "spell_cast"}}, 4, {"event": 3}]) == [11], "and which in events")
	cards.learn({"5": {"name": "A"}, "7": {"name": "B", "faces": [{"name": "C"}]}, "x": {}, "9": 4})
	check(cards.definition(5).name == "A" and cards.definition(7).name == "B" and cards.definition((1 << 28) + 7).name == "C", "definitions by number and face")
	check(cards.definition(0xffffff3).power == 2 and cards.definition(1234).name == "" and not cards.is_known(9), "what has no definition")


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
