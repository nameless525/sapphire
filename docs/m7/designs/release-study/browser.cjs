const assert=require("node:assert/strict"), {pathToFileURL}=require("node:url"),path=require("node:path");
const engine=process.argv[2] || 'chromium';
const data=JSON.parse(require('node:child_process').execFileSync('python3',
  ['-ISB',path.join(__dirname,'study.py'),'--json'], {maxBuffer:8*1024*1024}));
(async()=>{
  const browser=await require("playwright")[engine].launch({headless:true});
  try{
    const errors=[];
    const page=await browser.newPage({viewport:{width:1440,height:1030}});
    page.setDefaultTimeout(4000);
    page.on('pageerror', e=>errors.push(e.message));
    page.on("console",msg=>{if(msg.type()==='error')errors.push(msg.text())});
    await page.route(/^https?:/, req=>{errors.push(req.request().url());return req.abort()});
    await page.goto(pathToFileURL(path.join(__dirname,"calculator.html")).href);
    const read=async s=>await page.locator('#'+s).innerText();
    assert.equal(await read('compare'),'105.8–107.8');
    assert.match(await read('load'),/1,280/);
    assert.match(await read('caution'),/Active default/);
    assert.match(await read('gain'),/Matches the 10 h default/);
    await page.click('[data-p="15"]');
    assert.equal(await read('compare'),'85.8–87.8');
    assert.equal(await read('total'),'86.99–88.99');
    assert.match(await read('gain'),/20.0 weeks earlier/);
    assert.match(await read('caution'),/First pace to validate.*before the common lock/);
    await page.click('#reset');
    assert.equal(await read('total'),'106.99–108.99');
    await page.locator('[data-p="20"]').click();
    assert.equal(await page.locator('[aria-pressed="true"]').innerText(),'20 h');
    if(process.env.PREVIEW_DIR)await page.screenshot({path:path.join(process.env.PREVIEW_DIR,engine+'.png')});
    assert.equal(await read('total'),'76.99–78.99');
    assert.match(await read('gain'),/30.0 weeks earlier/);
    assert.match(await read('caution'),/Accelerated scenario.*before the common lock/);
    await page.locator('#scripts summary').click();
    await page.locator('#pairs summary').click();
    await page.click('#alternatives summary');
    for(const [name,count] of [['primary',36],['relief_S',30],['relief_H',18],['relief',12]]){
      await page.selectOption('#staff',name);
      assert.ok((await read('load')).includes('Reserve '+data.review_plans[name].standby_hours+' hours'));
      const waves=['S','H'].map(s=>data.assignments[s][data.review_plans[name][s].dispatch]);
      const actual=selector=>page.locator(selector).evaluateAll(rows=>rows.map(
        row=>Array.from(row.cells,c=>c.textContent)));
      const title=id=>id.split('/').slice(2).join(' ');
      const scripts=await actual('#scriptReads tr');
      assert.equal(scripts.length,count);
      assert.deepEqual(scripts,waves.flatMap((w,i)=>Object.entries(w.script_readers).map(
        ([id,keys])=>['SH'[i]+' '+id,keys.map(title).join(', '),String(keys.length*4)])));
      assert.deepEqual(await actual('#reads tr'),waves.flatMap((w,i)=>w.human_pairs.map(p=>
        ['SH'[i]+' '+p.reviewers[0].slice(0,-1),Object.keys(p.reading_hours_per_person_by_history_and_week).map(title).join(', '),p.hours_each_by_day.join(' / ')])));
    }
    await page.click('[data-p="24"]');
    assert.equal(await read('compare'),'71.8–73.8');
    assert.match(await read('capacity'),/Backup hours\s+7\s+22/);
    assert.match(await read('capacity'),/Interviewers with standby\s+3\s+7/);
    assert.match(await read('booking'),/Saturday/);
    await page.click('[data-p="25"]');
    assert.equal(await read('compare'),'69.8–71.8');
    assert.match(await read('capacity'),/Devices\s+14\s+44/);
    for (const w of [1430,930,820,790,390,320]){
      await page.setViewportSize({width:w,height:940});
      assert.equal(await page.evaluate(()=>document.documentElement.scrollWidth-innerWidth),0,'overflow '+w);
    }
    await page.setViewportSize({width:1200,height:930});
    let count=0;
    for(const r of data.scenarios){
      if(r.pace.includes(30))continue;
      const values=await page.evaluate(({plan,pace})=>{
        for(const [key,v] of Object.entries({staff:plan,S:pace[0],H:pace[1]}))document.getElementById(key).value=v;
        document.getElementById('staff').dispatchEvent(new Event('change',{bubbles:true}));
        return [document.getElementById('compare').innerText,document.getElementById('total').innerText];
      },r);
      assert.equal(values[0],r.comparable.map(n=>n.toFixed(1)).join('–'));
      assert.equal(values[1],r.with_main_traces.map(n=>n.toFixed(2)).join('–'));
      if(['buffered','current'].includes(r.plan)&&r.pace.every(n=>n===10))assert.match(await read('caution'),/Historical comparison only/);
      else if(!data.review_plans[r.plan].S.dispatch||r.pace[0]!==r.pace[1])assert.match(await read('caution'),/Research only/);
      assert.doesNotMatch(await read('output'),/NaN|undefined|Infinity|null/);
      count++;
    }
    assert.equal(count,84);
    await page.click('#reset');
    await page.click('[data-p="20"]');
    await page.fill('#gap','1');await page.fill('#witness','.5');await page.fill('#sign','.5');
    assert.equal(await read('total'),'80.99–82.99');
    await page.fill('#pilot','31');assert.equal(await read('total'),'111.99–113.99');
    await page.fill('#machines','0');assert.equal(await page.isVisible('#output'),false);
    await page.click('#reset');await page.click('#base');
    assert.match(await read('caution'),/Historical comparison only/);
    assert.match(await read('gain'),/17.4 weeks later/);
    assert.equal(await read('total'),'124.39–126.39');
    await page.fill('#machines','12');
    assert.equal(await read('total'),'125.58–127.58');
    await page.click('#other summary');await page.fill('#minutes','25');
    assert.equal(await read('total'),'156.20–156.20');
    await page.fill('#machines','');assert.equal(await page.isVisible('#output'),false);
    await page.click('#reset');
    assert.equal(await read('compare'),'105.8–107.8');
    assert.match(await read('caution'),/Active default/);
    assert.deepEqual(errors,[]);
    console.log(engine, count, "model comparisons, 6 widths, status labels, 36 script readers, alternate joins, validation and reset OK");
  }finally{await browser.close()}
})().catch(e=>{console.error(e);process.exitCode=1});
