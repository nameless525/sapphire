// Added to the existing sharp control only in the temporary export.
// Use the walk's already normalized vector and current strict bound verbatim.
// Do not generate a second slab test, next_up or normalization here.
impl One {
    pub(crate) fn admitted_sweep(self, dir: V, bound: f32, mover: bool) -> Option<Hit> {
        self.pair(false)
            .sweep(self.center, self.rotation, dir, bound, mover)
    }
}
