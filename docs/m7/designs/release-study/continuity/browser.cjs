// Optional offline UI checks. Run node browser.cjs chromium or webkit with Playwright.
const assert = require('node:assert/strict');
const path = require('node:path');
const {pathToFileURL} = require('node:url');
const engine = process.argv[2] || 'chromium';
(async()=>{
  const browser=await require('playwright')[engine].launch({headless:true});
  try {
    const errors=[];
    const page=await browser.newPage({viewport:{width:1400,height:1000}});
    page.setDefaultTimeout(4000);
    page.on('pageerror',e=>errors.push(e.message));
    page.on('console',e=>{if(e.type()==='error') errors.push(e.text())});
    await page.route(/^https?:/, r=>{errors.push(r.request().url());return r.abort()});
    await page.goto(pathToFileURL(path.join(__dirname,'explorer.html')).href);
    const result=()=>page.locator('#result').innerText();
    assert.equal(await result(),'104.6–106.6');
    await page.getByRole('button',{name:'Keep 20 h'}).click();
    assert.equal(await result(),'74.6–76.6');
    await page.getByRole('button',{name:'Six days'}).click();
    assert.equal(await result(),'70.6–72.6');
    assert.match(await page.locator('#odds').innerText(),/80.06%/);
    assert.match(await page.locator('#dates').innerText(),/73.33 . 73.48/);
    if (process.env.PREVIEW_DIR) await page.screenshot({path:path.join(process.env.PREVIEW_DIR,engine+'.png')});
    assert.match(await page.locator('#saturday').innerText(),/40.35%/);
    await page.locator('#decision').selectOption('60');
    assert.match(await page.locator('#late').innerText(),/25.1 weeks, giving 95.7–97.7/);
    await page.locator('#decision').selectOption('-1');
    assert.match(await page.locator('#late').innerText(),/104.6–106.6/);
    await page.locator('#decision').selectOption('0');
    const count=await page.evaluate(()=>{
      const change=(key,value)=>{const node=document.getElementById(key);
        node.value=value;node.dispatchEvent(new Event('change'))};
      let checked=0;
      for(const r of data.rows){
        change('prod',r.production_days);change('move',Number(r.advanced));
        change('roster',r.readers);change('pace',r.pace);
        const actual = document.getElementById('result').textContent;
        if(actual!==r.release.map(n=>n.toFixed(1)).join('–')) throw Error('case '+checked);
        if(!document.getElementById('dates').innerText.includes(r.with_main[0].toFixed(2))) throw Error('main');
        checked++;
      }
      return checked;
    });
    assert.equal(count,288);
    await page.getByRole('button',{name:'10 h default'}).click();
    assert.equal(await result(),'104.6–106.6');
    await page.getByRole('button',{name:'20 h reference'}).click();
    assert.equal(await result(),'82.0–84.0');
    await page.locator('#loss').selectOption('0');
    assert.match(await page.locator('#odds').innerText(),/100.00%/);
    for(const width of [1440,1024,821,768,540,390,320]){
      await page.setViewportSize({width,height:870});
      assert.ok(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth),'overflow '+width);
    }
    assert.deepEqual(errors,[]);
    console.log(engine,count+' comparisons, controls, offline and 7 widths passed');
  } finally { await browser.close() }
})().catch(e=>{console.error(e); process.exit(1)});

