//! Small authored fixtures from the move compiler, independent of any project registry.
use crate::PARTY_SLOTS;
use sapphire_moves::{EnemyDocument, MoveSetDocument};

pub(crate) fn slice() -> MoveSetDocument {
    MoveSetDocument::parse(include_str!("../../sapphire_moves/test_content/slice.moves.ron")).unwrap()
}
pub(crate) fn enemy() -> EnemyDocument {
    EnemyDocument::parse(include_str!("../../sapphire_moves/test_content/slice.enemy.ron")).unwrap()
}
pub(crate) fn party(member: usize) -> MoveSetDocument {
    let mut document = slice();
    let party =
        MoveSetDocument::parse(include_str!("../../sapphire_moves/test_content/party.moves.ron")).unwrap();
    document.intents.extend(party.intents);
    let mut assist = party.moves[member % PARTY_SLOTS].clone();
    assist.name = "swap_in".to_owned();
    document.moves.push(assist);
    document.fighter.as_mut().unwrap().health = [60, 90, 120][member % PARTY_SLOTS];
    document
}
