-- The party's three members start together. Board slots 1–4 follow the cast
-- in spawn order (leader, opponent, two reserves). Actor 5 is absent.
return {
    on_beat = function(tick)
        for actor = 1, 5 do
            sapphire.set_board(actor, sapphire.is_on_field(actor))
        end
    end,
}
