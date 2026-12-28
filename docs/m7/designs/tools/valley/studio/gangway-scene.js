// Local Studio diorama. The ground plane is y=0 and ticket 1 faces +x.
// The camera, clothing, shadows and quay dressing are presentation only.
function sapphireGangwayScene(canvas) {
  "use strict";
  const ctx = canvas.getContext("2d", {alpha:false});
  const plate = document.createElement("canvas");
  const scratch = plate.getContext("2d", {alpha:false});
  const X=[1,0,0], Y=[0,1,0], Z=[0,0,1];
  const point = p => [p.x,p.y,p.z];
  const add = (p,q,t=1) => [p[0]+q[0]*t,p[1]+q[1]*t,p[2]+q[2]*t];
  const sub = (p,q) => add(p,q,-1);
  const cross = (a,b) => [a[1]*b[2]-a[2]*b[1],a[2]*b[0]-a[0]*b[2],a[0]*b[1]-a[1]*b[0]];
  const unit = v => {
    const len=Math.hypot(...v);
    return v.map(x=>x/len);
  };
  const clamp = (x,low,high) => Math.max(low,Math.min(high,x));
  const square = [[-1,-1],[1,-1],[1,1],[-1,1]];
  const sole = [[-1,-.68],[-.78,-1],[.68,-1],[1,-.60],[1,.60],[.68,1],[-.78,1],[-1,.68]];
  const ring = n=>Array.from({length:n},(_,i)=>[Math.cos(2*i*Math.PI/n),Math.sin(2*i*Math.PI/n)]);
  const six=ring(6), eight=ring(8), twelve=ring(12);
  const wood=0x875437, oak=0x624738, rope=0xe2be81, iron=0x394e4b, brass=0xd9a247;
  const lanes=[0x167259,0xb64c27];
  const waterY=-1.24;
  const length=9.6;
  let width,height,frame,screenDepth,rgba,depth,base,ground,lastView;
  let left,top,padX,padY;
  let scale,c,s,lift,flat,cx,cy,center,sun,detail;
  function project(p) {
    const x=p[0]-center[0],y=p[1]-center[1],z=p[2]-center[2];
    const far=x*s+z*c;
    return [cx+scale*(x*c-z*s)-left,cy+scale*(far*lift-y*flat)-top,scale*(far*flat+y*lift)];
  }

  // Orthographic depth buffer, derived from Studio's inn rasterizer. Work
  // in sample coordinates throughout. Color 0 is a shadow on the deck only.
  function triangle(a,b,d,paint) {
    const x0=Math.max(0,Math.ceil(Math.min(a[0],b[0],d[0])));
    const y0=Math.max(0,Math.ceil(Math.min(a[1],b[1],d[1])));
    const x1=Math.min(width-1,Math.floor(Math.max(a[0],b[0],d[0])));
    const y1=Math.min(height-1,Math.floor(Math.max(a[1],b[1],d[1])));
    if (x0>x1 || y0>y1) return;
    const bx=b[0]-a[0],by=b[1]-a[1],bz=b[2]-a[2];
    const dx=d[0]-a[0],dy=d[1]-a[1],dz=d[2]-a[2];
    const nx=by*dz-bz*dy,ny=bz*dx-bx*dz,nz=bx*dy-by*dx;
    if (Math.abs(nz)<1e-7) return;
    const normal=Math.sign(nz)/Math.hypot(nx,ny,nz);
    const light=(nx*sun[0]+ny*sun[1]+nz*sun[2])*normal;
    const sky=(nz*lift-ny*flat)*normal;
    const tone=.67+.45*Math.max(light,0)+.08*sky+.05*(1-normal*nz);
    const red=(paint>>16)*tone, green=((paint>>8)&255)*tone, blue=(paint&255)*tone;
    const du=dy/nz,dv=-by/nz;
    for(let y=y0;y<=y1;++y) {
      let u=(x0-a[0])*du-(y-a[1])*dx/nz;
      let v=(x0-a[0])*dv+(y-a[1])*bx/nz;
      for(let x=x0,i=y*width+x;x<=x1;++x,++i,u+=du,v+=dv) {
        if (u<-.000001 || v<-.000001 || u+v>1.000001) continue;
        const z=a[2]+bz*u+dz*v;
        if (paint===0) {
          if (Math.abs(z-depth[i])>scale*.009) continue;
          const p=((y+top)*base.width+x+left)*4;
          rgba[4*i]=base.data[p]*.64;
          rgba[4*i+1]=base.data[p+1]*.68;
          rgba[4*i+2]=base.data[p+2]*.76;
        } else if (z>depth[i]) {
          depth[i]=z;
          rgba[4*i]=red;
          rgba[4*i+1]=green;
          rgba[4*i+2]=blue;
        }
      }
    }
  }

  function quad(a,b,d,e,color) {
    a=project(a); b=project(b); d=project(d); e=project(e);
    triangle(a,b,d,color);
    triangle(d,e,a,color);
  }
  // A shell is a set of cross sections, each given as height, two radii,
  // optional band color and offset along the facing axis.
  function shell(origin,axis,face,sections,color,outline=eight) {
    const side=cross(axis,face);
    let prev;
    for (const [h,rx,rz=rx,paint=color,offset=0] of sections) {
      const p=add(add(origin,axis,h),face,offset);
      const next=outline.map(([u,v])=>project([
        p[0]+face[0]*rx*u+side[0]*rz*v,
        p[1]+face[1]*rx*u+side[1]*rz*v,
        p[2]+face[2]*rx*u+side[2]*rz*v
      ]));
      if (prev) {
        for (let i=0; i<next.length; i++) {
          const j=(i+1)%next.length;
          triangle(prev[i],next[i],next[j],paint);
          triangle(prev[i],next[j],prev[j],paint);
        }
      }
      prev=next;
    }
  }
  function box(p,w,h,d,color,x=X) {
    shell(p,Y,x,[[-h,0],[-h,w,d],[h,w,d],[h,0]],color,square);
  }
  function ball(p,r,color) {
    shell(p,Y,X,[[-r,0],[-.62*r,.79*r],[0,r],[.62*r,.79*r],[r,0]],color,eight);
  }
  function beam(p,q,r,color,end=r,outline=six) {
    const v=sub(q,p),h=Math.hypot(...v);
    const axis=unit(v),face=unit(cross(axis,Math.abs(axis[2])>.95 ? X : Z));
    shell(p,axis,face,[[0,0],[0,r],[h,end],[h,0]],color,outline);
  }
  function apron(x) {
    const f=clamp(Math.min(x,length-x)/2.4,0,1);
    return .64+.60*(1-f*f*(3-2*f));
  }

  function water() {
    // The channel and its reflections are set dressing. Keep the ripples
    // fixed in world space, including when tracking one traveler.
    const line=project([length/2,waterY,0])[1];
    for (let y=0,i=0;y<height;++y) {
      const v=clamp(.68+(y-line)/(scale*6.9),0,1);
      for(let j=0;j<width;++j,i+=4) {
        rgba[i]=131-77*v; rgba[i+1]=190-52*v; rgba[i+2]=173-40*v; rgba[i+3]=255;
      }
    }
    let seed=314;
    const random=()=>((seed=seed*16807%2147483647)/2147483647);
    const patches=[0x619f91,0x74aa99,0x4c8e83,0x9dc1a5,0xb9d4bb];
    for(let i=0;i<900;++i) {
      const x=random()*20-5,z=random()*28-16;
      const [u,v]=project([x,waterY,z]);
      const span=.07+random()*.64,d=.008+random()**3*.045;
      const shade=patches[i%patches.length];
      if(u < -scale || u>width+scale || v < -scale || v>height+scale) continue;
      quad([x-span,waterY,z],[x,waterY,z-d],[x+span,waterY,z],[x+.11,waterY,z+d],shade);
      if (i%3===0) {
        quad([x,waterY,z+.095],[x+.2,waterY,z+.08],[x+.46,waterY,z+.095],
             [x+.16,waterY,z+.112],0xbcd4bd);
      }
    }
    // Shadow of the span in three values, leaving the sides readable.
    for(let i=0;i<3;++i) {
      const y=waterY+.002*(i+1), inset=i*.20;
      quad([-.1,y,-1.6+inset],[10,y,-1.6+inset],[10,y,.86-inset],[-.1,y,.86-inset],
           [0x3d867f,0x326f6a,0x2d605c][i]);
    }
  }

  function landing(side) {
    const x=side ? length : 0, k=side ? 1 : -1;
    const at=(a,y,z)=>[x+k*a,y,z];
    const stone=[0xc1b59b,0xcabd9c,0xb9af95,0xb9b299,0xc7bc9f];
    box(at(4.8,-.75,0),4.8,.71,6.6,0x8f8975);
    for(let j=-10;j<=9;++j) {
      const z=(j+.5)*.66;
      for(let i=0;i<=6;++i) {
        const p=at((i+.5)*.8,-.114,z);
        shell(p,Y,X,[[-.114,.398,.328],[.102,.398,.328],[.114,.387,.317],[.114,0]],
              stone[(i*3+j+10)%5],square);
        if((i+j)%4===0) {
          const speck=add(add(p,Y,.115),X,.17*Math.sin(j));
          shell(speck,Y,X,[[0,.029,.012],[0,0]],0xa3987c,six);
        }
      }
      for(let i=0;i<3;++i) {
        box(at(.05,-.415-i*.375,z),.061,.18,.325,0x807e6d+i*0x0b0b09);
      }
    }
    // Colored inlay at the mouth, plus the travel direction at the front.
    const color=lanes[side];
    box(at(.058,-.006,0),.052,.008,1.24,color);
    const z=-k*.6;
    for(const n of [-1,1]) {
      quad(at(.34,.003,z),at(.54,.003,z+n*.18),at(.64,.003,z+n*.18),at(.44,.003,z),color);
    }
    for(const end of [-1,1]) {
      const p=at(.31,0,end*1.71);
      shell(add(p,Y,.001),Y,X,[[0,.24,.21],[0,0]],0x8c8069);
      shell(p,Y,X,[[-.03,0],[0,.19],[.068,.19],[.092,.114],[.38,.114],
        [.38,.17],[.45,.17],[.47,.14],[.47,0]],iron,twelve);
      for(let j=0;j<3;++j) shell(p,Y,X,[[.13+.04*j,.129],[.163+.04*j,.129]],rope,twelve);
      const post=at(.06,0,end*1.26);
      if(detail && end>0) continue;
      box(post,.074,.92,.074,wood);
      box(add(post,Y,.92),.088,.040,.088,iron);
      box(add(post,Y,.96),.068,.021,.068,brass);
      for(let i=0;i<3;++i) box(add(post,Y,.697+.04*i),.083,.016,.083,rope);
    }
    // The signal staff stays on the far side to keep the lane visible.
    const mast=at(.36,0,-1.75);
    beam(mast,add(mast,Y,1.95),.037,oak,.026);
    ball(add(mast,Y,1.95),.058,brass);
    const flag=(a,h,b=0)=>at(.36+a,1.84-h,-1.75+b);
    quad(flag(0,0),flag(.34,.02,.11),flag(.34,.39,.11),flag(0,.37),color);
    quad(flag(.34,.02,.11),flag(.80,.15),flag(.80,.36),flag(.34,.39,.11),color);
    quad(flag(.11,.15,.047),flag(.20,.08,.076),flag(.30,.17,.107),flag(.20,.28,.076),0xfce7b6);
    for(let i=0;i<3;++i) {
      const p=at(1.12+i*.63,.30,-2.28-(i%2)*.20);
      box(add(add(p,Y,-.30),X,.10),.44,.001,.36,0x948567);
      box(p,.295,.30,.28,0x96603b);
      for (let j=-2;j<=2;++j) {
        box(add(add(p,X,.112*j),Z,.278),.054,.25,.01,j%2===0 ? 0xbf834e : 0xab7043);
      }
      for (const j of [-1,1]) {
        box(add(p,X,j*.24),.021,.31,.306,0x574534);
        box(add(p,Y,j*.24),.298,.036,.297,0xd3a567);
      }
      if(i===1) {
        for(const dx of [-.132,.132]) {
          const sack=add(add(p,Y,.30),X,dx);
          shell(sack,Y,X,[[0,.111,.151],[.10,.122,.169],[.26,.102,.125],[.30,.053,.077],
                [.33,.041,.041,wood],[.39,.076],[.39,0]],0xdbc18d);
        }
      }
    }
    for(const [u,v] of [[2.04,1.86],[2.61,2.11],[3.08,1.66]]) {
      const p=at(u,0,v);
      shell(p,Y,X,[[.001,.35,.27],[.001,0]],0x8c8069,twelve);
      shell(p,Y,X,[[0,.21],[.05,.224],[.10,.231,.231,iron],[.29,.248],[.53,.229],
        [.58,.22,.22,iron],[.62,.206],[.62,.18,.18,rope],[.60,0]],wood,twelve);
    }
    // Low banks of sedge and clusters of yellow flowers.
    for (const z of [-3.33,2.68]) {
      for (let j=0;j<19;++j) {
        const p=at(.49+j*.105,.004,z+.17*Math.sin(j*13));
        const lean=.23*Math.sin(j*7), h=.11+.22*(1+Math.cos(j*5));
        const q=add(add(p,X,lean),Y,h);
        shell(p,Y,X,[[0,.22,.20],[0,0]],0x837d51,six);
        const green=j%2 ? 0x6e813e : 0x899d48;
        shell(p,Y,X,[[0,.125],[h*.47,.095,.108,green,lean*.42],[h,0,0,green,lean]],green,six);
        if(j%3===1) ball(q,.055,0xffba39);
      }
    }
  }

  function span() {
    box([4.8,-.187,0],4.80,.086,.63,oak);
    for (let i=0;i<48;++i) {
      const x=i*.20, q=x+.20, a=apron(x), b=apron(q);
      quad([x,-.045,-a],[q,-.045,-b],[q,-.045,b],[x,-.045,a],oak);
      const edge=(sign,y=0)=>[[x+.005,y,sign*a],[q-.005,y,sign*b]];
      const [l,r]=edge(-1), [m,n]=edge(1);
      const paint=[0xc39059,0xd0a066,0xc5945c,0xc69760,0xd1a16a][i%5];
      quad(l,r,n,m,paint);
      quad(m,n,[n[0],-.113,n[2]],[m[0],-.113,m[2]],wood);
      quad(l,m,[m[0],-.113,m[2]],[l[0],-.113,l[2]],oak);
      quad(r,n,[n[0],-.113,n[2]],[r[0],-.113,r[2]],oak);
      for(const sign of [-1,1]) {
        const z=sign*((a+b)*.5-.105);
        const pin=[x+.1,.001,z];
        shell(pin,Y,X,[[0,.019],[0,0]],iron,six);
        if(i%3===0) {
          const end=(x+.12)%1;
          quad([x+.05,.001,sign*end*.4],[x+.064,.001,sign*end*.53],
            [x+.058,.001,sign*end*.41],[x+.035,.001,sign*end*.22],0xaa774c);
        }
      }
    }
    for(const sign of [-1,1]) {
      const rail=(i,y)=>[i*1.2,y,sign*apron(i*1.2)];
      for(let i=1;i<8;++i) {
        const y=sign>0?.57:.86;
        const pile=rail(i,0);
        if(i%2===0) {
          const p=rail(i,waterY);
          shell(p,Y,X,[[.01,.33,.20],[.01,.30,.18]],0x96bbac,twelve);
          shell(p,Y,X,[[.01,.23,.16],[.01,.19,.13]],0x6b9787,twelve);
          shell(p,Y,X,[[0,.112],[.45,.098],[1.22,.086,.086,wood]],oak);
        }
        if(detail && sign>0) continue;
        box(add(pile,Y,(y-.26)/2),.056,(y+.26)/2,.056,wood);
        box(add(pile,Y,y-.016),.068,.035,.068,iron);
        for(let j=0;j<2;++j) box(add(pile,Y,y-.154+.043*j),.063,.018,.063,rope);
      }
      for(let i=0;i<8;++i) {
        const y=sign>0?.57:.86;
        const a=rail(i,i===0?.75:y-.105), b=rail(i+1,i===7?.75:y-.105);
        let p=a;
        for(let j=1;j<=5;++j) {
          const t=j/5;
          const q=add(add(a,sub(b,a),t),Y,-.48*t*(1-t));
          if(!(detail && sign>0)) beam(p,q,.022,rope);
          p=q;
        }
      }
    }
  }

  function skiff() {
    const origin=[2.83,waterY+.01,-3.29];
    const forward=[.956,0,.294], across=cross(Y,forward);
    const hull=[[-1,-.30],[-.5,-.90],[.4,-1],[.84,-.60],[1,0],[.84,.60],[.4,1],[-.5,.90],[-1,.30]];
    shell(origin,Y,forward,[[.002,1.77,.59],[.002,0]],0x367e74,hull);
    shell(origin,Y,forward,[[.003,1.58,.52],[.003,1.40,.39],[.29,1.55,.49],[.33,1.56,.5,rope],
      [.36,1.56,.5,wood],[.36,1.49,.44,brass],[.17,1.39,.38,oak],[.17,0,0,wood]],iron,hull);
    for (const x of [-.72,.12,.76]) {
      box(add(add(origin,forward,x),Y,.28),.11,.036,.41,0xcd9357,forward);
    }
    for (const k of [-1,1]) {
      const p=add(add(origin,across,k*.185),Y,.346);
      beam(add(p,forward,-1.04),add(p,forward,.85),.029,rope);
      box(add(p,forward,.84),.23,.019,.054,wood,forward);
    }
    const tail=add(add(origin,forward,-1.53),Y,.36), mid=[.47,-.46,-2.91];
    beam(tail,mid,.019,rope);
    beam(mid,[0,.05,-2.31],.019,rope);
    beam([0,.05,-2.31],[-.31,.18,-1.71],.019,rope);
  }

  const wardrobe = [
    // Coat, trim, skin, hair, sash
    [0x267962,0x184e45,0xc4845d,0x372721,0xf3bd5e],
    [0xcc6236,0x823c28,0xe4a476,0x432d23,0xf6d084],
    [0x2b907e,0x1a534b,0xe3a173,0x733e27,0xd8ead6],
    [0xe17b41,0x943d25,0x9c6046,0x322724,0xffdc9b]
  ];
  function actor(a) {
    const front=[a.dx,0,a.dz], left=cross(Y,front);
    const hip=[a.x,a.hipY,a.z];
    const pos=(h,x,z=0)=>add(add(add(hip,Y,h),front,x),left,z);
    const [coat,trim,skin,hair,sash]=wardrobe[a.ticket-1];
    const lean=.026*a.speed;
    const trouser=0x33464b, boot=0x563e32;
    for (let i=0;i<2;++i) {
      const knee=point(a.knees[i]),foot=a.feet[i], ankle=point(foot);
      beam(point(a.hips[i]),knee,.081,trouser,.058,eight);
      ball(knee,.057,trouser);
      beam(knee,ankle,.056,trouser,.037,eight);
      beam(ankle,add(ankle,sub(knee,ankle),.38),.046,boot,.059,eight);
      beam(add(ankle,sub(knee,ankle),.32),add(ankle,sub(knee,ankle),.39),.062,wood);
      // The boot fits a 230 × 110 mm rectangle centered 45 mm ahead of
      // its ankle. A planted boot keeps its own heading through the bend.
      shell(ankle,Y,[foot.dx,0,foot.dz],[
        [-.075,0,0,boot,.045],[-.075,.115,.055,boot,.045],[-.052,.115,.055,0x342f2a,.045],
        [-.016,.106,.054,boot,.04],[.012,.070,.046,boot,.012],[.052,.041,.043],[.052,0]
      ],boot,sole);
    }

    shell(hip,Y,front,[[-.085,0],[-.085,.112,.156,trim],[-.06,.117,.158,sash],
      [.086,.098,.134],[.121,.106,.139,boot],[.129,.106,.139,sash],
      [.31,.138,.174,coat,lean*.8],[.448,.13,.193,coat,lean],[.496,.095,.144,coat,lean],
      [.5,0,0,trim,lean]],coat,twelve);
    // A wool scarf and a sling bag give each figure a readable facing.
    shell(pos(.50,lean),Y,front,[[-.054,0],[-.027,.143,.184],[-.004,.114,.143],
      [.048,.099,.112],[.048,0]],sash);
    beam(pos(.412,lean+.091,.129),pos(.118,.024,-.138),.018,boot);
    box(pos(.075,-.065,-.138),.095,.087,.055,boot,front);
    box(pos(.131,-.065,-.142),.101,.031,.057,wood,front);
    box(pos(.097,-.063,-.201),.02,.024,.005,brass,front);
    ball(pos(.111,.108),.018,brass);
    for(let i=0;i<2;++i) {
      const sign=i===0?1:-1;
      const swing=sign*a.arm*.47-.11;
      const shoulder=pos(.422,lean,sign*.172);
      const reach=(p,t,d)=>add(add(p,Y,-d*Math.cos(t)),front,d*Math.sin(t));
      const elbow=add(reach(shoulder,swing,.288),left,.052*sign);
      const wrist=reach(elbow,swing+.29+a.speed*.08,.247);
      ball(shoulder,.067,coat);
      beam(shoulder,elbow,.071,coat,.058,eight);
      ball(elbow,.059,coat);
      beam(elbow,wrist,.059,coat,.04,eight);
      beam(add(wrist,sub(elbow,wrist),.19),wrist,.045,trim);
      beam(add(wrist,sub(elbow,wrist),.055),wrist,.046,sash);
      beam(wrist,reach(wrist,swing+.17,.087),.037,skin,.032);
      ball(reach(wrist,swing+.17,.086),.033,skin);
    }
    const head=pos(.65,lean+.018);
    beam(pos(.5,lean),head,.053,skin);
    shell(head,Y,front,[[-.1,0,0,skin,.036],[-.08,.076,.066,skin,.024],
      [-.01,.107,.089],[.064,.093,.087],[.089,.063,.062],[.10,0]],skin,twelve);
    shell(head,Y,front,[[-.045,0,0,hair,-.084],[.016,.088,.098,hair,-.031],
      [.046,.117,.101],[.091,.091,.082],[.119,0]],hair,twelve);
    for (const k of [-1,1]) {
      ball(add(add(head,front,.096),left,.034*k),.010,hair);
      ball(add(add(head,front,-.003),left,.085*k),.018,skin);
    }
    shell(head,Y,front,[[-.038,0,0,skin,.094],[-.026,.025,.015,skin,.101],
      [.01,0,0,skin,.099]],skin,six);
    if(a.ticket===1 || a.ticket===4) {
      ball(add(add(head,front,-.105),Y,.076),.071,hair);
      beam(add(head,Y,.074),add(add(head,front,-.112),Y,.072),.051,trim);
      if(a.ticket===4) shell(head,Y,front,[[.033,.11,.105],[.054,.12,.106]],sash);
    } else {
      const brim=a.ticket===3 ? .155 : .121;
      const wool=a.ticket===3 ? 0xc28940 : trim;
      shell(head,Y,front,[[.045,0],[.045,brim,brim*.94],[.066,brim,brim*.94,sash],
        [.068,.112,.102],[.105,.096,.086],[.13,.055,.056],[.132,0]],wool,twelve);
    }
  }

  // Flat projected silhouettes. Sample the clean deck color once at each
  // pixel, so overlapping shadow segments do not multiply the attenuation.
  function shadow(a) {
    const drop=p=>[p.x+.44*p.y,.001,p.z-.46*p.y];
    const stamp=(p,r,w=r)=>shell(p,Y,X,[[0,r,w],[0,0]],0);
    const limb=(p,q,r)=>{
      const n=unit(cross(sub(q,p),Y));
      quad(add(p,n,r),add(p,n,-r),add(q,n,-r),add(q,n,r),0);
      stamp(p,r); stamp(q,r);
    };
    const h=drop({x:a.x,y:a.hipY,z:a.z});
    const neck=drop({x:a.x,y:a.hipY+.47,z:a.z});
    const crown=drop({x:a.x,y:a.hipY+.67,z:a.z});
    limb(h,neck,.18);
    limb(neck,crown,.106);
    for(let i=0;i<2;++i) {
      const k=drop(a.knees[i]), f=drop(a.feet[i]);
      limb(drop(a.hips[i]),k,.071);
      limb(k,f,.054);
      stamp(f,.125,.062);
    }
  }

  function labels(actors,ratio,dpr) {
    const size=width/ratio, r=size<480 ? 10 : 12;
    const edge=r+5,gap=2*r+4;
    const marks=actors.map(a=>{
      const [u,v]=project([a.x,a.hipY+.835,a.z]);
      return {id:a.ticket,x:u/ratio,y:v/ratio,at:u/ratio};
    }).sort((a,b)=>a.x-b.x||a.id-b.id);
    // Least squared displacement with a fixed gap between labels.
    // Subtract the gaps, pool adjacent out-of-order groups, then
    // restore the gaps. This handles all four tickets in one cluster.
    const groups=[];
    marks.forEach((m,i)=>{
      let at=m.x-i*gap, n=1;
      while(groups.length && groups[groups.length-1].at>at) {
        const last=groups.pop();
        at=(at*n+last.at*last.n)/(n+last.n);
        n+=last.n;
      }
      groups.push({at,n});
    });
    let i=0;
    for (const g of groups) {
      const x=clamp(g.at,edge,size-edge-gap*(marks.length-1));
      for (let k=0;k<g.n;k++,i++) marks[i].at=x+i*gap;
    }
    ctx.save();
    ctx.setTransform(dpr,0,0,dpr,0,0);
    ctx.textAlign="center"; ctx.textBaseline="middle";
    ctx.font="bold "+(r+2)+"px -apple-system, BlinkMacSystemFont, sans-serif";
    for(const m of marks) {
      const x=clamp(m.at,edge,size-edge), y=Math.max(edge,m.y-r-9);
      const ink=m.id%2 ? "#104c41" : "#953d23";
      ctx.strokeStyle=ink; ctx.lineWidth=1.6;
      ctx.beginPath(); ctx.moveTo(x,y); ctx.lineTo(m.x,m.y); ctx.stroke();
      ctx.beginPath(); ctx.arc(x,y,r,0,2*Math.PI);
      ctx.fillStyle=ink; ctx.fill();
      ctx.strokeStyle="#fff5dd"; ctx.lineWidth=1.5; ctx.stroke();
      ctx.fillStyle="#fff"; ctx.fillText(m.id,x,y+.5);
    }
    ctx.restore();
  }

  // A tracked shot translates an orthographic camera. Cache an overscanned
  // patch of the quay, including depth. The camera moves by integer samples
  // on that patch, so planted boots, planks and shadows move together.
  function background(w,h,angle,follow,ratio) {
    detail=!!follow;
    c=Math.cos(angle*Math.PI/180); s=Math.sin(angle*Math.PI/180);
    lift=detail ? .31 : .48;
    flat=Math.sqrt(1-lift*lift);
    const away=-.37*s+.39*c;
    sun=[-.37*c-.39*s,away*lift-.84*flat,away*flat+.84*lift];
    center=[length/2,.85,0];
    const extent=12.8;
    scale=detail ? Math.min(w/2.2,h/2.55)
      : Math.min((w-40*ratio)/(extent*c+1.9*Math.abs(s)+.84),
                 (h-53*ratio)/(1.99*flat+(extent*Math.abs(s)+1.68*c)*lift));
    padX=detail ? Math.ceil(scale*.91) : 0;
    padY=detail ? Math.ceil(scale*.31) : 0;
    width=w+2*padX; height=h+2*padY;
    cx=width/2; cy=height/2+(detail ? 0 : 15*ratio);
    if(detail) {
      // Anchor to the same world grid on every seek. Otherwise the
      // fractional phase of the most recent patch would affect a replay.
      const [x,y]=project([follow.x,.86,follow.z]);
      cx-=Math.round(x-cx);
      cy-=Math.round(y-cy);
    }
    if (!base || base.width!==width || base.height!==height) {
      base=scratch.createImageData(width,height);
      ground=new Float32Array(width*height);
    }
    rgba=base.data; depth=ground;
    depth.fill(-Infinity);
    water();
    skiff();
    landing(0);
    landing(1);
    span();
    left=padX;
    top=padY;
  }

  function restore() {
    width=frame.width; height=frame.height;
    rgba=frame.data; depth=screenDepth;
    if(!detail){
      depth.set(ground); rgba.set(base.data);
      return;
    }
    for(let row=0;row<height;row++){
      const src=(top+row)*base.width+left;
      depth.set(ground.subarray(src,src+width),row*width);
      rgba.set(base.data.subarray(src*4,(src+width)*4),row*width*4);
    }
  }

  return (actors,focus,angle) => {
    const w=canvas.clientWidth,h=canvas.clientHeight;
    if (!w || !h) return;
    const follow=actors.find(a=>a.ticket===focus);
    const ratio=Math.min(2,Math.sqrt(1550000/(w*h)));
    const dpr=Math.min(window.devicePixelRatio||1,ratio);
    const view=[w,h,angle,focus,dpr].join();
    const W=Math.round(w*ratio), H=Math.round(h*ratio);
    if(!frame || W!==frame.width || H!==frame.height) {
      plate.width=W;
      plate.height=H;
      frame=scratch.createImageData(W,H);
      screenDepth=new Float32Array(W*H);
    }
    if (canvas.width!==Math.round(w*dpr) || canvas.height!==Math.round(h*dpr)) {
      canvas.width=Math.round(w*dpr);
      canvas.height=Math.round(h*dpr);
    }
    left=top=0;
    if(follow && lastView===view) {
      const [x,y]=project([follow.x,.86,follow.z]);
      left=Math.round(x-W/2); top=Math.round(y-H/2);
    }
    if(view!==lastView || left<0 || left>2*padX || top<0 || top>2*padY) {
      left=top=0;
      background(W,H,angle,follow,ratio);
      lastView=view;
    }
    restore();
    actors.forEach(shadow);
    actors.forEach(actor);
    if(canvas.width===W && canvas.height===H) ctx.putImageData(frame,0,0);
    else {
      scratch.putImageData(frame,0,0);
      ctx.drawImage(plate,0,0,canvas.width,canvas.height);
    }
    if(!detail) labels(actors,ratio,dpr);
  };
}
