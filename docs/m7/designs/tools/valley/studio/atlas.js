/* An authored, unscaled plan of the study sites. A route is a confirmed
 * observation, never the inferred location of a traveler. */
function sapphireAtlas(host) {
  const trees = [
    [6,97,9], [80,86,6], [167,109,5], [220,105,3], [396,96,10], [541,92,5],
    [811,108,13], [879,136,9], [739,77,8], [18,223,6], [59,265,4],
    [502,182,7], [750,186,6], [353,224,4], [599,192,5], [874,173,8],
    [27,406,8], [6,375,5], [213,367,8], [279,398,6], [363,387,6],
    [835,412,5], [900,369,7], [679,300,5], [918,295,6], [668,417,7],
    [306,446,6], [475,429,7], [102,436,6], [829,463,12]
  ];
  const defs = `<defs>
    <linearGradient id="sky" x2="0" y2="1"><stop stop-color="#bad8d3"/><stop offset="1" stop-color="#ffe4b1"/></linearGradient>
    <linearGradient id="land" x2=".3" y2="1">
      <stop stop-color="#8aa881"/><stop offset=".62" stop-color="#cbd099"/><stop offset="1" stop-color="#b6bd76"/>
    </linearGradient>
    <linearGradient id="stream" x2=".7" y2=".5"><stop stop-color="#82c3c2"/><stop offset="1" stop-color="#478fa1"/></linearGradient>
    <linearGradient id="turf" x2=".1" y2="1"><stop stop-color="#d4d397"/><stop offset="1" stop-color="#a5b677"/></linearGradient>
    <linearGradient id="ridge-shade" x2=".7" y2="1"><stop stop-color="#719977"/><stop offset="1" stop-color="#a1b77f"/></linearGradient>
    <radialGradient id="gold-light"><stop stop-color="#ffffcc"/><stop offset=".33" stop-color="#ffce69" stop-opacity=".9"/><stop offset="1" stop-color="#fb9f2b" stop-opacity="0"/></radialGradient>
    <pattern id="row" width="8" height="8" patternTransform="rotate(22)" patternUnits="userSpaceOnUse"><rect width="3.4" height="8" fill="#a67939" opacity=".34"/></pattern>
    <pattern id="ripples" width="91" height="31" patternUnits="userSpaceOnUse">
      <path fill="none" stroke="#e3f7e5" stroke-width="1.6" stroke-linecap="round" opacity=".47" d="M6 8l19 -2m12 18 30-4m-9-13 7-1m5 17 8-1"/>
    </pattern>
    <pattern id="thatch" width="7" height="7" patternUnits="userSpaceOnUse">
      <path stroke="#742f20" opacity=".44" d="M0 4h7"/>
    </pattern>
    <g id="fir">
      <ellipse rx="7" ry="2.1" cx="2" cy="-1" fill="#405f47" opacity=".4"/>
      <path d="M0 0v-12" stroke="#493b24" stroke-width="2.3"/>
      <path fill="#295d4e" d="M0-29 -6-16 -3-16 -9-6 -4-8 -7-3 0-4 9-3 5-10 8-8 4-17 6-16Z"/>
      <path fill="#528263" d="M0-29 -6-16 -3-16 -9-6 -4-8 -7-3 0-5 -2-6 0-12 -2-12Z"/>
    </g>
    <g id="fruit">
      <ellipse rx="12" ry="3" fill="#54714a" opacity=".42"/>
      <path d="M0 0v-14l6-6m-6 11-6-8" stroke="#714b2c" fill="none" stroke-width="3"/>
      <path d="M-10-12 -12-18 -5-24 3-25 11-20 11-13 3-8 -5-8Z" fill="#4c7641"/>
      <path d="M-12-18 -5-24 3-25 8-20 0-16 -7-11Z" fill="#82973f"/>
      <g fill="currentColor"><circle r="2" cx="-7" cy="-17"/><circle r="1.7" cx="6" cy="-18"/><circle r="2" cy="-22"/><circle r="1.8" cy="-12"/></g>
    </g>
    <g id="cabin" stroke-linejoin="round">
      <path fill="#475c43" opacity=".36" d="m-19 1 9 5 40-7-10-8Z"/>
      <path fill="#fae0b1" stroke="#614932" stroke-width="1.3" d="M-18-18 H19V-3L-7 2 -18 -2Z"/>
      <path fill="#be895a" d="m-7-11 25-7v14L-7 1Z"/>
      <path fill="#8a4732" stroke="#553f2e" stroke-width="1.3" d="M-22-15 -12-32 10-35 23-18 -5-12Z"/>
      <path fill="#cf7044" d="m-11-31 21-3 11 15-24 5Z"/>
      <path fill="url(#thatch)" d="m-11-31 21-3 11 15-24 5Z"/>
      <path fill="#f4daa0" d="M-21-13 -12-29 -4-12Z"/>
      <path stroke="#634529" stroke-width="2" fill="none" d="M-18 -12v10m11 3v-13m25-4v13m-35-6 10 2 25-5m-30-14v9"/>
      <path fill="#554631" d="M-15-1v-10h6V0ZM-2-10l6-1v5l-6 1ZM9-12l5-1v5l-5 1Z"/>
      <path fill="#ffda80" d="M-1-9h4v2h-4ZM10-11h3v2h-3Z"/>
      <path fill="#8c6248" d="M2-28v-11h6v10Z"/>
    </g>
    <g id="bridge">
      <path stroke="#504a31" stroke-width="17" d="M-36 0H34"/>
      <path stroke="#b98954" stroke-width="13" d="M-36 0H34"/>
      <path stroke="#eed096" stroke-width="13" stroke-dasharray="3 2" d="M-36 0H34"/>
      <path stroke="#48372b" stroke-width="2.6" stroke-linecap="round" d="M-36-12H34M-36 2V-15M-17 2V-15M15 2V-15M33 2V-15"/>
    </g>
    <g id="reed"><path d="M0 0q3-10 8-12M0 0l-5-15M0 0V-18M0 0l-12-8m12 8 4-16" fill="none" stroke="#547347" stroke-width="2.6"/></g>
  </defs>`;
  function use(id,x,y,s=1) {
    return `<use href="#${id}" transform="translate(${x} ${y}) scale(${s})"/>`;
  }
  const clumps = trees.map(([x,y,n],j) => {
    let cells = "";
    for(let i=0;i<n;i++){
      const scale = (0.64 + ((i * 17 + j * 19) % 13) / 23) * (y>300?1.3:0.87);
      cells += use("fir", x+(i%5)*14+((j*3+i*7)%8), y+Math.floor(i/5)*10+((j+i*3)%10), scale.toFixed(2));
    }
    return cells;
  }).join("");
  const torrent = "M 330 48 Q 308 99 288 104 C 240 120 367 146 330 196 S 242 258 294 306";
  const channel = "M-30 322 C 150 293 190 267 350 306 S 535 329 634 266 S 830 199 999 249";
  const ford = "M115 163 C 192 175 245 153 329 166 S 413 197 451 247";
  const bank = "M115 163 C 137 192 194 223 272 248 S 400 239 451 247";
  const openWater = "M463 265 Q514 281 529 349";
  const freight = "M540 369 Q632 367 681 371 T803 331";
  const ridge = "M686 149 Q607 157 575 211 T463 269";
  const roads = [ford,bank,freight,ridge].map(d=>`<path d="${d}"/>`).join("");
  const sky = `<rect width="960" height="118" fill="url(#sky)"/>
  <circle cx="657" cy="44" r="29" fill="#ffdf9e"/>
  <path fill="#fdf3d7" d="M48 42q27-18 53-8 22-14 34-3 20 0 30 12Zm398-10q20-10 35-8 8-12 26-6 12-5 37 8l12 6Zm307 3q9-11 26-11 18-20 39-1l22 12Z"/>
  <path fill="#889e97" d="M0 46 53 27 121 63 201 2 254 55 350 24 420 51 511 0 584 55 613 38 705 74 827 34 851 52 913 7 960 29 V129H0Z"/>
  <path fill="#fff0ce" d="m154 38 47-36 38 39-31-15-12 10-9-11Zm307-9 50-29 57 43-44-16-16 8-5-16ZM875 35l38-28 39 18-38-5-3 11-9-4Z"/>
  <path fill="#47746a" d="M0 49 43 65 78 53 154 80 260 34 324 87 390 63 443 79 531 49 570 61 596 52 675 87 756 23 832 66 870 46 945 56 960 44 V138H0Z"/>
  <path fill="#7ea28c" d="m0 66 49 6 29-19 38 38 62 2 82-59-22 36-53 45 104 19H0Zm611 29 145-72-55 56 194 39H575Z"/>
  <path fill="#b5c6a0" d="m240 49 20-15 17 15-16-7-4 5-3-4Zm478-6 38-20 28 16-22-4-6 7-6-9Z"/>`;
  const farmland = `<path d="M0 72Q115 107 290 80T611 91Q700 119 785 81T960 64V460H0Z" fill="url(#land)"/>
    <path fill="#a0b885" d="M0 82 207 123 170 132 35 124 0 160ZM330 83Q462 101 617 81L558 95 521 126 412 148 368 120Z"/>
    <path fill="url(#ridge-shade)" d="M490 194 552 132 627 96 686 87 749 104 849 88 960 80V170L807 162 661 199 554 222Z"/>
    <path fill="#aebf7e" d="M528 186Q581 107 732 116L826 148Q704 165 672 187T517 212Z"/>
    <path fill="#e4cb88" d="M34 159l101-25 91 12-15 44-106 15-92-16Z"/>
    <g fill="none" stroke="#507854" stroke-width="1.3" opacity=".4">
      <path d="M0 139Q80 101 209 128T312 75 M0 145Q103 108 177 132T289 112M0 215 Q154 217 191 201T296 204 M0 227 Q92 220 178 217T300 204"/>
      <path d="M410 88Q556 119 476 151T440 220 M399 98Q524 118 462 147T428 217"/>
      <path d="M443 256Q578 232 628 217T744 189 823 153 948 160 M485 232Q617 215 658 196T759 170 854 148 960 151"/>
      <path d="M159 334Q247 311 340 363T471 384M137 345Q201 320 317 370T495 409M98 354Q189 340 259 364T445 426"/>
    </g>
    <path fill="url(#turf)" d="M0 358 Q80 298 260 344T489 389 739 283 960 260 V460H0Z"/>
    <path fill="#e5c77a" d="m78 362 92-12 81 61-68 30-119-38ZM588 340l91-17 53 38-88 37-70-25Z"/>
    <path fill="url(#row)" d="m78 362 92-12 81 61-68 30-119-38ZM588 340l91-17 53 38-88 37-70-25Z"/>
    <path fill="#7e9a64" d="M0 420Q99 380 217 460H0ZM730 460Q855 425 960 343V460Z"/>
    <g fill="none" stroke-linejoin="round" stroke-linecap="round">
      <g stroke="#9c915d" stroke-width="12">${roads}</g>
      <g stroke="#f6d59a" stroke-width="8">${roads}</g>
    </g>`;
  function river(d,width) {
    return `<g fill="none"><path d="${d}" stroke="#698668" stroke-width="${width+10}"/>
      <path d="${d}" stroke="#f3e4ae" stroke-width="${width+6}"/>
      <path d="${d}" stroke="url(#stream)" stroke-width="${width}"/>
      <path d="${d}" stroke="url(#ripples)" stroke-width="${width}"/></g>`;
  }
  const buildings=`<g>
    ${use("cabin",111,170,1.02)}${use("cabin",72,176,.68)}
    ${Array.from({length:2},(_,j)=>Array.from({length:4},(_,i)=>use("fruit",145+i*23-j*11,163+j*26,.92)).join("")).join("")}
    ${Array.from({length:8},(_,i)=>use("reed",220+(i*53)%48,267+(i*17)%15,.81)).join("")}
    ${Array.from({length:5},(_,i)=>use("reed",301+i*8,257+(i*7)%15,.63)).join("")}
    <path fill="#82553a" stroke="#4f4433" stroke-width="1.8" d="M406 277l58-9 15 28-62 10Z"/>
    <path stroke="#cf9760" stroke-width="29" stroke-dasharray="5 2" d="M412 294l60-10"/>
    <path stroke="#4f4433" stroke-width="5" stroke-linecap="round" d="M418 305v-13M471 297v-13M464 272v-9"/>
    ${use("cabin",431,268,1.18)}${use("cabin",396,267,.75)}
    <path fill="none" stroke="#644931" stroke-width="3" d="M463 272v-33h-13v7"/>
    <path fill="#59422f" d="M444 245h12v14h-12zM441 245l9-6 9 6Z"/>
    ${use("cabin",529,359,1.05)}${use("cabin",569,375,.82)}${use("cabin",504,378,.88)}
    <path fill="#996049" stroke="#553c2e" stroke-width="1.7" d="M522 373q18-34 37-1v13h-37Z"/>
    <path d="M530 382v-6q9-18 20 0v6Z" fill="#493d2c"/>
    <path d="M751 300v-44h13l5 47M786 311l3-65h13l6 68" fill="#a65e45" stroke="#613c2c" stroke-width="2"/>
    <path d="M750 258h15m22-11h17" stroke="#634329" stroke-width="4"/>
    <path d="M790 321v-45l26-16 1 14 33-16v56z" fill="#b07951" stroke="#563f35" stroke-width="2"/>
    <path d="m790 275 27-15v14l33-16" fill="none" stroke="#553a2c" stroke-width="5"/>
    <path d="m804 284 37-7v16l-37 7Z" fill="#614934" stroke="#9a694b" stroke-width="2"/>
    ${use("cabin",767,326,1.12)}${use("cabin",804,339,.86)}${use("cabin",861,331,.72)}
  </g>`;
  const label=(x,y,name,width,side=false)=>`<g transform="translate(${x} ${y})"><g class="map-name">
    <rect x="${-width/2}" y="-15" width="${width}" height="30" rx="5" fill="${side?"#f7eed6":"#16392f"}" stroke="${side?"#9b9268":"#d6cf9c"}"/>
    <text y="6" fill="${side?"#22473b":"#fff7e6"}" font-size="17" font-weight="650" text-anchor="middle">${name}</text></g></g>`;
  host.innerHTML=`<svg viewBox="0 0 960 460" role="img" aria-labelledby="map-title map-desc">
    <title id="map-title">Winter freight in the valley</title><desc id="map-desc"></desc>
    ${defs}${sky}${farmland}${river(torrent,31)}${river(channel,51)}
    <path fill="#4c7769" d="M279 51 309 30 336 39 360 27 409 65 373 56 356 66 328 62 316 52 306 66Z"/>
    <path d="M0 401Q119 408 221 461H0ZM633 460Q870 432 960 367V460Z" fill="#6a905f"/>
    ${clumps}${buildings}
    <g id="proof"></g>
    ${label(116,101,"Orchard",99)}${label(339,125,"Ford",68,true)}
    ${label(183,255,"Reed bank",112,true)}${label(431,195,"Quay",71)}
    ${label(697,82,"Ridge",83)}${label(534,413,"Market",90)}${label(813,366,"Foundry",100)}
    <g transform="translate(57 370)" fill="#f8e7bd" stroke="#355e50" stroke-width="1">
      <circle r="25" fill="#f8e7bd" fill-opacity=".65"/>
      <path d="M0-30 5-5 23 0 5 5 0 21 -5 5 -23 0 -5-5Z"/>
      <path fill="#355e50" d="M0-30 5-5 0 0 -5-5ZM0 0 0 21 -5 5 -23 0Z"/>
    </g>
  </svg>`;
  const art=host.querySelector("#proof");
  const cross=(x,y,yes)=>`<g transform="translate(${x} ${y})">
    <circle r="12" fill="${yes?"#164b36":"#8e3822"}" stroke="#ffeed0" stroke-width="2.3"/>
    <path fill="none" stroke="#ffeed0" stroke-width="3.2" stroke-linecap="round"
      d="${yes?"M-6 0l4 5 8-10":"M-4-4l8 8m0-8-8 8"}"/></g>`;
  const line=(d,color)=>`<g fill="none" stroke-linecap="round"><path d="${d}" stroke="${color}" stroke-width="8"/>
      <path d="${d}" stroke="#f9e6ae" stroke-width="3" stroke-dasharray="6 10"/></g>`;
  const vessel=(x,y)=>`<g transform="translate(${x} ${y})">
    <ellipse cy="9" rx="32" ry="6" fill="#376c71"/><path d="M-34-4l67-5-9 14-46 5Z" fill="#805130" stroke="#513828" stroke-width="2"/>
    <path d="M-26-5h43l-6-12h-29z" fill="#f6d592" stroke="#724027" stroke-width="2"/>
    <path d="M-8-4v-38" stroke="#553e32" stroke-width="2.4"/>
    <path d="M-6-38L22-16 -6-14Z" fill="#fff2cb" stroke="#8d6c40"/>
    <path d="M-8-43l19 4-19 4Z" fill="#b64220"/></g>`;
  return function paint(f,day) {
    const m=f.market, g=f.freight, s=f.society;
    let parts="", facts=[];
    const flood=m && m.closed.includes(1);
    const reed=m && !m.closed.includes(3);
    if(flood) parts+=`<path d="M284 124 C311 141 366 159 319 201" stroke="#548fa3" stroke-linecap="round" opacity=".78" stroke-width="55" fill="none"/>`;
    if(!flood && m) parts+=`<path d="M308 166l48 5" stroke="#d0c591" stroke-linecap="round" stroke-dasharray="5 7" stroke-width="7"/>`;
    if(m) {
      if(m.first_edge) parts+=line(m.first_edge===7?bank:ford,"#1d7159");
      parts+=cross(335,169,!flood)+cross(274,245,reed);
      facts.push(flood?"Ford flooded.":"Ford open.",reed?"Reed bank open.":"Reed bank closed.");
      if(m.lit) {
        parts+=`<circle cx="450" cy="253" r="29" fill="url(#gold-light)"/><path d="M446 249h8v8h-8z" fill="#fffeda"/>`;
        facts.push("The crew bought lamp oil.");
      }
      if(f.ferry.boarded) {
        parts+=line(openWater,"#285f6f")+vessel(502,319);
        facts.push("The ferry sailed with "+f.ferry.boarded+" aboard.");
      } else {
        parts+=vessel(420,322)+cross(460,310,false);
        facts.push("The ferry stayed at the quay.");
      }
    }
    if(g.market>=2) parts+=`<circle cx="540" cy="376" r="30" fill="url(#gold-light)"/><path fill="#fff5bb" d="M535 381q-6-3 2-10l2 5 3-9q10 12 2 14Z"/>`;
    if(s.opened_on) {
      parts+=use("cabin",699,153,1.37)+use("cabin",644,157,.9);
      parts+=cross(737,143,!!s.extra_capacity);
      facts.push(s.extra_capacity?"Ridge shed offering a slot.":"Ridge shed built and idle.");
    } else {
      parts+=`<path fill="none" stroke="#537457" stroke-dasharray="7 6" stroke-width="2.7" d="M643 129 704 113 737 136 668 159Z"/>`;
    }
    if(g.mode==="porter"||g.mode==="workshop") parts+=line(ridge,"#a46423");
    if(g.foundry>0) parts+=line(freight,"#6d5334");
    art.innerHTML=parts;
    host.querySelector("#map-desc").textContent="Schematic through day "+day+". "+facts.join(" ")+
      " Delivered sacks. Market "+g.market+", foundry "+g.foundry+".";
    host.querySelector("svg").classList.toggle("fruitless",!m||!m.pollinated);
  };
}
