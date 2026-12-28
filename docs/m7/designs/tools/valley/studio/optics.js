/* Read two independent diagnostics. There is no date or shared generation
 * between the offline riverbed edit control and the booked quay lamp. */
function sapphireOptics(root, field) {
  "use strict";
  const q=s=>root.querySelector(s);
  const ford=field.ford;
  const names=["Full geometry","Individual choices","Joint selection"];
  const descriptions=["Reference with both cues","Gauge hides the opening","Both cues survive"];
  root.innerHTML=`<div class="intro"><div><p class="kicker">The valley &nbsp; / &nbsp; Light and water</p>
    <h1 id="light-title">What disappears at a distance?</h1>
    <p class="dek">At low water the gauge and a patch of stone under the deck should both be visible. At high water neither should be. Try simplifying the bridge.</p>
  </div></div>
  <div class="opt-controls">
    <label>Approach <select id="distance">
      <option value="0">96 m · left</option><option value="1">120 m · left</option>
      <option value="2">120 m · right</option><option value="3" selected>144 m · right</option>
    </select></label>
    <label>Visibility <select id="weather">
      <option value="0">Clear</option><option value="1">Mist</option><option value="2">Rain</option>
    </select></label>
    <label>Water depth <select id="height">
      <option value="0">0.25 m · low</option><option value="1">2 m · high</option><option value="2">0.25 m · returned</option>
    </select></label>
  </div>
  <div class="opt-studies">${ford.variants.map((v,i)=>`<figure>
     <h3>${names[i]}</h3>
     <canvas width="${ford.width}" height="${ford.height}" role="img"></canvas>
     <figcaption>
     <b class="${v.qualified?"":"miss"}">${descriptions[i]}</b>
     <p>${v.triangles} triangles · ${v.vertices} vertex slots</p>
     <p>${v.qualified?"Both signals in all 12 views":"Second signal lost in all 12 views"}</p></figcaption>
    </figure>`).join("")}</div>
  <p class="opt-caption" aria-live="polite"></p>
  <p class="aside-note">The enlarged squares are the 88 × 44 luminance samples of a synthetic cross-section. The two smaller versions occupy the same 72-vertex bucket. This checks the visible distinction in these views. It grants no permission to cross.</p>
  <div class="intro quay-intro"><div>
    <p class="kicker">The quay &nbsp; / &nbsp; Day 3</p><h2>Where the light reaches</h2>
    <p class="dek">The quay’s posted oil receipt powers a separate eight-room lighting study. Close the first shutter, then try a window without the lamp.</p>
    </div>
    <div class="choose"><label for="aperture">Light source and shutters</label>
      <select id="aperture">
       <option value="paid_open">Lamp · open</option><option value="paid_shut">Lamp · first shutter closed</option>
       <option value="missed_open">No oil · open at night</option><option value="blue_window">Window · daylight only</option>
      </select></div></div>
    <figure class="opt-rooms"><svg role="img" viewBox="0 0 1056 222" aria-label="Eight rooms, from the lamp room to the skylight"></svg>
      <figcaption aria-live="polite"></figcaption></figure>
    <details class="research"><summary>Inspect the linear light reaching each room</summary>
      <p>Each swatch uses the same display curve, x divided by (1 + x) followed by the sRGB transfer function. The values below retain positive contributions too small for an 8-bit swatch. Precomputed coefficients apply only to this fixed chain of diffuse rooms.</p><div id="room-values"></div></details>`;
  function displayFord() {
    const view=ford.views[3*Number(q("#distance").value)+Number(q("#weather").value)];
    const cut=Number(q("#height").value);
    const high=cut===1;
    const level=ford.levels_q16[cut];
    const gap=(ford.deck_q16-level)/65536;
    const note=high?"Both signs are submerged.":"Full geometry and joint selection retain both bright regions.";
    q(".opt-caption").textContent=`${view.distance_m} m · ${view.weather} · Water ${Math.abs(gap)} m ${gap<0?"above":"below"} the deck. ${note}`;
    root.querySelectorAll("canvas").forEach((canvas,i)=>{
      const ctx=canvas.getContext("2d"), pixels=ctx.createImageData(ford.width,ford.height);
      let pos=0;
      for(const [count,v] of view.images[i][high?1:0]) {
        for(let k=0;k<count;k++){
          pixels.data[pos++]=v; pixels.data[pos++]=v; pixels.data[pos++]=v; pixels.data[pos++]=255;
        }
      }
      if(pos!==pixels.data.length) throw new Error("Incomplete ford sample");
      ctx.putImageData(pixels,0,0);
      canvas.setAttribute("aria-label",names[i]+". "+(high?"Both cues submerged.":descriptions[i]));
    });
  }
  const channel=x=>{
    const v=x/(1+x);
    return Math.round(255*(v<=0.0031308?12.92*v:1.055*v**(1/2.4)-.055));
  };
  const number=v=>v===0?"0":v<.0001?v.toExponential(3):String(+v.toPrecision(5));
  function displayRooms() {
    const selected=q("#aperture").value, trial=field.quay[selected];
    const svg=q(".opt-rooms svg");
    let marks="";
    trial.rooms.forEach((rgb,i)=>{
      const x=17+i*128, color="rgb("+rgb.map(channel).join(",")+")";
      const open=(i%2===1)||((trial.doors>>(i/2-1))&1);
      if(i>0)marks+=`<path stroke="#bbd5c2" stroke-width="4" d="M${x-7} 52v${open?40:121}${open?"m0 41v40":""}"/>`;
      marks+=`<g transform="translate(${x} 47)"><title>${field.rooms[i]} · ${rgb.map(number).join(", ")}</title>
        <path fill="${color}" d="M0 0H114V131H0Z"/>
        <path fill="none" stroke="#f4fff2" stroke-opacity=".42" d="M1 1h112v129H1zM1 1l21 22h71l20-22M1 130l21-22h71l20 22M22 23v85M93 23v85"/>
        <text fill="#f7f4e9" text-anchor="middle" x="57" y="-14" font-weight="600" font-size="15">${field.rooms[i]}</text>
        <text x="57" y="157" text-anchor="middle" fill="#dfede4" font-size="14">${number(Math.max(...rgb))}</text>
        </g>`;
    });
    svg.innerHTML=marks;
    q(".opt-rooms figcaption").textContent=({
      paid_open:"The lamp lights all eight rooms. The peak channel falls from 204 in the first to roughly 10⁻⁸ in the last.",
      paid_shut:"The ticket hall still receives light. Closing the shutter leaves the waiting room and every room beyond it at exactly zero.",
      missed_open:"This time the oil was late. There is no lamp or daylight contribution anywhere.",
      blue_window:"The lamp remains unlit. Daylight enters through the bay window and reaches both sides."
    })[selected]+" The numbers give the largest linear channel.";
    q("#room-values").innerHTML=`<table><thead><tr><th>Room</th><th>Red</th><th>Green</th><th>Blue</th></tr></thead><tbody>
      ${trial.rooms.map((rgb,i)=>`<tr><th scope="row">${field.rooms[i]}</th>${rgb.map(v=>`<td>${number(v)}</td>`).join("")}</tr>`).join("")}</tbody></table>`;
  }
  root.querySelector(".opt-controls").onchange=displayFord;
  q("#aperture").onchange=displayRooms;
  displayFord(); displayRooms();
}
