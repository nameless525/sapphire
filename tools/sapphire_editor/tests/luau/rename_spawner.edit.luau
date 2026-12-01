-- Renames a zone's spawner, in the zone, in every encounter the zone lists that names it and in every zone's exit
-- that arrives at it, as one step of undo (M6 T20), then saves: `sapphire_editor <zone> --run
-- rename_spawner.edit.luau`. An encounter names a spawner by its name alone, so one listed by another zone keeps
-- its name there. `tests/luau.rs` runs it on a copy of the Lantern Ward and of the town, whose exit arrives at
-- the ward's spawner.

local FROM = "boss"
local TO = "court_dais"

-- A RON string of a name, as a command's text takes one: Luau's `%q` spells a plain name as RON does.
local function ron(text)
	return string.format("%q", text)
end

local function run(command, ...)
	editor.run(string.format(command, ...))
end

-- Each encounter's path by its ID, as a zone lists them.
local encounters = {}
for _, encounter in editor.documents("Encounter") do
	if encounter.id then
		encounters[encounter.id] = encounter.path
	end
end

-- An entry's path in a list, by its key: a name where the entry has one, else its place.
local function entry(list, key)
	if type(key) == "number" then
		return string.format("%s[%d]", list, key)
	end
	return string.format("%s[%q]", list, key)
end

local zones = editor.documents("Zone")
local renamed = 0
for _, zone in zones do
	if table.find(editor.keys(zone.path, "spawners"), FROM) then
		-- A step needs a document to begin on: the zone, which the step's first edit is of.
		run("Open(%s)", ron(zone.path))
		editor.step(string.format("rename the spawner %s to %s", FROM, TO), function()
			run("SetProperty(path: %s, value: %s)", ron(string.format("spawners[%q].name", FROM)), ron(ron(TO)))
			for _, at in editor.keys(zone.path, "encounters") do
				local id = editor.get(zone.path, string.format("encounters[%d]", at))
				local path = encounters[id]
				if not path then
					error(string.format("%s: `encounters[%d]`: no encounter has the ID %s", zone.path, at, id))
				end
				for _, wave in editor.keys(path, "waves") do
					local spawners = string.format("waves[%d].spawners", wave)
					for _, place in editor.keys(path, spawners) do
						local named = string.format("%s[%d]", spawners, place)
						if editor.get(path, named) == FROM then
							run("Open(%s)", ron(path))
							run("SetProperty(path: %s, value: %s)", ron(named), ron(ron(TO)))
						end
					end
				end
			end
			-- An exit names the spawner it arrives at in the zone it leads to, so any zone's exit to this one.
			for _, other in zones do
				for _, key in editor.keys(other.path, "exits") do
					local exit = entry("exits", key)
					local here = editor.get(other.path, exit .. ".to") == zone.id
					if here and editor.get(other.path, exit .. ".arrive") == FROM then
						run("Open(%s)", ron(other.path))
						run("SetProperty(path: %s, value: %s)", ron(exit .. ".arrive"), ron(ron(TO)))
					end
				end
			end
		end)
		renamed += 1
	end
end
if renamed == 0 then
	error(string.format("no zone has a spawner `%s`", FROM))
end
run("SaveAll")
print(string.format("renamed the spawner %s to %s in %d zone(s)", FROM, TO, renamed))
