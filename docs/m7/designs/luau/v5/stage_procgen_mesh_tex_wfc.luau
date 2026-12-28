--!strict
--@stage
--@grants sim_read, render, mesh, material, events, platform

-- SapphireHostApi v5.7 zero-alloc L5 Stage Procedural Graphics showcase:
-- Pooled DynamicMeshHandle (G2 @0 CoreVertexMl16) & DynamicTexHandle (256 B staging + delta mips),
-- cross-mode pure-integer KernelMath.noise_fill_tile_buf / noise_curl3_buf, zero-PSO texture override,
-- tier-guarded Desktop DL/DH compute/custom pass with deterministic mobile fallback, and one-way WFC projection.

local vtxBuf = buffer.create(128 * Stage.mesh.CORE_VERTEX_ML16_STRIDE)
local idxBuf = buffer.create(192 * 2)
local meshCmdBuf = buffer.create(Stage.mesh.DYN_MESH_UPLOAD_STRIDE)
for i, v in ipairs({ 0, 1, 2, 2, 1, 3 }) do
    buffer.writeu16(idxBuf, (i - 1) * 2, v)
end
local splinePtsBuf = buffer.create(8 * 12)
local noiseReqBuf = buffer.create(KernelMath.NOISE_TILE_REQ_STRIDE)
local texPxBuf = buffer.create(16 * 16 * 4)
local texCmdBuf = buffer.create(Stage.render.DYN_TEX_UPLOAD_STRIDE)
local curlInBuf = buffer.create(16 * 12)
local curlOutBuf = buffer.create(16 * 12)
local bindBuf = buffer.create(Stage.render.CUSTOM_DISPATCH_STRIDE)
local passBindBuf = buffer.create(Stage.render.CUSTOM_DISPATCH_STRIDE)
local paramBuf = buffer.create(64)
buffer.writeu32(bindBuf, 28, 64) -- param_bytes
buffer.writeu16(passBindBuf, 24, 1) -- pass_kind: surface
buffer.writeu32(passBindBuf, 28, 64) -- param_bytes
local wfcBuf = buffer.create(64 * Stage.sim_read.WFC_CELL_STRIDE)

-- Module-init pooled resource allocation (0 per-frame creation; paired release handler below).
local MESH_EXTENT = vector.create(32, 8, 32)
local pooledMesh, _meshErr = Stage.mesh.create_dynamic_mesh(128, 192, "mat:procgen_cliff")
local pooledTex, _texErr = Stage.render.create_dynamic_texture(16, 16, "rgba8_unorm")
local matInst = Stage.material.create_instance("mat:procgen_cliff")

for i = 0, 7 do
    buffer.writef32(splinePtsBuf, i * 12, i * 1.5)
    buffer.writef32(splinePtsBuf, i * 12 + 4, 0.5)
    buffer.writef32(splinePtsBuf, i * 12 + 8, 0.0)
end

Stage.events.when(Stage.events.procgen_ready, function(ev)
    local dynMesh, dynTex = pooledMesh, pooledTex
    local cells = Stage.sim_read.wfc_result_buf(ev.session, wfcBuf, 64)
    if cells == 0 or dynMesh == nil or dynTex == nil then
        return
    end

    -- 1. Pack CoreVertexMl16 dynamic geometry + spline bridge + batch mesh upload (0 PSOs).
    for i = 0, 3 do
        local cx = buffer.readu16(wfcBuf, i * Stage.sim_read.WFC_CELL_STRIDE)
        local cz = buffer.readu16(wfcBuf, i * Stage.sim_read.WFC_CELL_STRIDE + 4)
        -- Vertex positions are 0..1 inside the bounds given to the upload.
        Stage.mesh.pack_vertex_ml16(vtxBuf, i, vector.create(cx, 0, cz) / MESH_EXTENT, 0x7F00, 0x00000000, 0xDCE6F2FF)
    end
    Stage.mesh.upload_dynamic_mesh(dynMesh, vtxBuf, 4, idxBuf, 6, vector.create(0, 0, 0), MESH_EXTENT)
    Stage.mesh.extrude_spline_mesh(dynMesh, splinePtsBuf, 8, 0.75, 6)
    Stage.render.pack_handle(meshCmdBuf, 0, dynMesh)
    buffer.writeu32(meshCmdBuf, 8, 0) -- vtx_offset
    buffer.writeu32(meshCmdBuf, 12, 4) -- vtx_count
    buffer.writeu32(meshCmdBuf, 16, 0) -- idx_offset
    buffer.writeu32(meshCmdBuf, 20, 6) -- idx_count
    Stage.mesh.submit_dynamic_uploads_batch(meshCmdBuf, vtxBuf, idxBuf, 1)

    -- 2. Pure-integer 16x16 procedural noise tile + 3D curl velocity field + dirty-rect texture upload & mips.
    buffer.writeu32(noiseReqBuf, 0, ev.commit_tick)
    buffer.writei32(noiseReqBuf, 4, 0)
    buffer.writei32(noiseReqBuf, 8, 0)
    buffer.writei32(noiseReqBuf, 12, 4096)
    buffer.writeu16(noiseReqBuf, 16, 16)
    buffer.writeu16(noiseReqBuf, 18, 16)
    buffer.writeu8(noiseReqBuf, 20, 1) -- grad2
    buffer.writeu8(noiseReqBuf, 21, 3) -- octaves
    buffer.writeu16(noiseReqBuf, 22, 16384)
    buffer.writeu32(noiseReqBuf, 24, 131072)
    buffer.writeu32(noiseReqBuf, 28, 0)
    local _tiles = KernelMath.noise_fill_tile_buf(noiseReqBuf, texPxBuf, 1)
    local _curled = KernelMath.noise_curl3_buf(ev.commit_tick, curlInBuf, curlOutBuf, 16, 4096)

    Stage.render.upload_texture_rect(dynTex, 0, 0, 16, 16, texPxBuf)
    Stage.render.pack_handle(texCmdBuf, 0, dynTex)
    buffer.writeu16(texCmdBuf, 12, 16) -- w
    buffer.writeu16(texCmdBuf, 14, 16) -- h
    buffer.writeu32(texCmdBuf, 20, 16 * 4) -- src_row_stride
    buffer.writeu16(texCmdBuf, 24, 1) -- rgba8
    Stage.render.submit_texture_uploads_batch(texCmdBuf, texPxBuf, 1)
    Stage.render.generate_texture_mips(dynTex)
    Stage.material.set_texture_override(matInst, 0, dynTex)

    -- 3. Tier-guarded Desktop DL/DH custom WGSL compute & surface pass with deterministic mobile fallback (SAP061).
    local tier = Stage.render.active_tier()
    if tier == "DH" or tier == "DL" then
        local compErr = Stage.render.dispatch_compute("proc:erosion_normal_dt", 1, 1, 1, bindBuf, paramBuf)
        if compErr == "tier_fallback_required" then
            Stage.render.upload_texture_rect(dynTex, 0, 0, 16, 16, texPxBuf)
        end
        Stage.render.submit_custom_pass("proc:stylized_rim_dt", dynMesh, passBindBuf, paramBuf)
    else
        -- Mobile ML/MH deterministic CPU tile fallback (0 custom compute PSOs; 1 L6_SKINNING locked).
        Stage.render.upload_texture_rect(dynTex, 0, 0, 16, 16, texPxBuf)
    end

    local _meshes, _meshBytes, _meshCap, _uploads = Stage.mesh.dynamic_mesh_stats_fast()
    local _gMeshB, _gTexB, _cUsed, _cCap, _disp, _fallbacks = Stage.render.procgen_gpu_stats_fast()
end)

Stage.events.when(Stage.events.display_changed, function(ev)
    local dynMesh, dynTex = pooledMesh, pooledTex
    if ev.thermal_tier >= 3 and dynMesh ~= nil and dynTex ~= nil then
        Stage.material.clear_texture_override(matInst, 0)
        Stage.mesh.release_dynamic_mesh(dynMesh)
        Stage.render.release_dynamic_texture(dynTex)
        pooledMesh = nil
        pooledTex = nil
    end
end)
