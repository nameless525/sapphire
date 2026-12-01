-- Checks that every spawner an encounter names is its zone's (M6 T20): for each zone, each encounter it lists, by
-- its ID, and each name in each of its waves. Reads only. Run from the repository's root, it checks the shipped
-- content: `sapphire_editor --run tools/sapphire_editor/tests/luau/check_spawners.edit.luau`. A problem names the
-- encounter's file and the path in it, as the cook's refusal would, and fails the run.

local problems = {}

local encounters = {}
for _, encounter in editor.documents("Encounter") do
	if encounter.id then
		encounters[encounter.id] = encounter.path
	end
end

local checked = 0
for _, zone in editor.documents("Zone") do
	local spawners = {}
	for _, name in editor.keys(zone.path, "spawners") do
		spawners[name] = true
	end
	for _, at in editor.keys(zone.path, "encounters") do
		local id = editor.get(zone.path, string.format("encounters[%d]", at))
		local path = encounters[id]
		if not path then
			table.insert(problems, string.format("%s: `encounters[%d]`: no encounter has the ID %s", zone.path, at, id))
			continue
		end
		for _, wave in editor.keys(path, "waves") do
			for _, place in editor.keys(path, string.format("waves[%d].spawners", wave)) do
				local named = string.format("waves[%d].spawners[%d]", wave, place)
				local name = editor.get(path, named)
				if not spawners[name] then
					table.insert(
						problems,
						string.format("%s: `%s`: the zone %s has no spawner `%s`", path, named, zone.path, name)
					)
				end
				checked += 1
			end
		end
	end
end

if #problems > 0 then
	error(table.concat(problems, "\n"), 0)
end
print(string.format("every one of %d spawners the encounters name is their zone's", checked))
