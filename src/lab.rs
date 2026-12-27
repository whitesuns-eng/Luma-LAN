//! Offline impairment lab. No adapters, sockets or timers on the production network.
use super::*;
#[derive(Default)]
pub(crate) struct Lab{
    loss:u32, delay:u32, jitter:u32, outage:u32, kbps:u32, both:bool, result:String,
}
impl Lab{
    pub(crate) fn ui(&mut self,ui:&mut egui::Ui,dup:bool){
        ui.collapsing("Лаборатория сети · 30 с",|ui|{
            ui.small("Изолированный тест · UDP 50 × 256 Б/с. Сбой на 10-й секунде. Ноль — без ограничения.");
            ui.add(egui::Slider::new(&mut self.loss,0..=100).text("Потери %"));
            ui.add(egui::Slider::new(&mut self.delay,0..=1000).text("Задержка, мс"));
            ui.add(egui::Slider::new(&mut self.jitter,0..=500).text("Джиттер ±мс"));
            ui.add(egui::Slider::new(&mut self.outage,0..=15).text("Обрыв, с"));
            ui.add(egui::Slider::new(&mut self.kbps,0..=2048).text("Кбит/с на путь"));
            ui.checkbox(&mut self.both,"Применить сбои и к резерву");
            if ui.button("Смоделировать").clicked(){
                let (lost,worst,p95,copies)=self.run(dup);
                self.result=format!("Не доставлено {lost}/1500 · пауза потерь {worst} мс · p95 {} · копий {copies}",p95.map(|v|format!("{v} мс")).unwrap_or("—".into()));
            }
            ui.label(&self.result);
        });
    }
    fn run(&self,dup:bool)->(u32,u32,Option<u32>,u32){
        let mut b=Board::default();let mut queues=vec![];
        for i in 0..2{
            let(tx,q)=mpsc::channel(16);queues.push(q);
            b.lanes.insert((2,i),Path{tx,connection:i+1,name:String::new(),remote:SecretKey::from_bytes(&[1;32]).public(),ack:Instant::now(),h:Health{ready:true,..Default::default()}});
        }
        b.selected.insert(2,0);b.guard.spare.insert(2,1);
        let mut seed=721u32;
        let mut roll=||{seed=seed.wrapping_mul(1664525).wrapping_add(1013904223);seed>>8};
        let(mut lost,mut streak,mut worst,mut extra)=(0,0,0,0);
        let mut samples=vec![];let mut free=[0u32;2];let mut gap=[0u64;2];
        for t in (0u32..30000).step_by(20){
            let mut pkt=vec![0;256];pkt[0]=0x45;pkt[9]=17;
            for i in 0..2{
                let p=b.lanes.get_mut(&(2,i)).unwrap();
                p.ack=Instant::now()-Duration::from_millis(gap[i].min(2000));
                if i==0||self.both{p.h.rtt=(2*self.delay).into();p.h.jitter=self.jitter as f32;p.h.loss=self.loss as f32;}
            }
            b.forward(2,pkt,dup);
            let mut arrival=None;let mut sent=0u32;
            for (i,q) in queues.iter_mut().enumerate(){
                let impaired=i==0||self.both;
                let down=impaired&&((10000..10000+self.outage*1000).contains(&t)||roll()%100<self.loss);
                gap[i]=if down{gap[i]+20}else{0};
                if q.try_recv().is_err(){continue}
                sent+=1;if down{continue}
                let wire=if self.kbps==0{0}else{2144u32.div_ceil(self.kbps)};
                if free[i]>t+250{continue}
                free[i]=free[i].max(t)+wire;
                let delay=if impaired{(self.delay+roll()%(2*self.jitter+1)).saturating_sub(self.jitter)}else{30};
                let d=free[i]-t+delay;
                arrival=Some(arrival.map_or(d,|a:u32|a.min(d)));
            }
            extra+=sent.saturating_sub(1);
            if let Some(ms)=arrival{samples.push(ms);streak=0;}else{lost+=1;streak+=20;worst=worst.max(streak);}
        }
        samples.sort_unstable();(lost,worst,samples.get(samples.len()*95/100).copied(),extra)
    }
}
#[test]
fn isolated_lab(){
    let mut l=Lab::default();assert_eq!(l.run(true).0,0);
    l.outage=5;l.both=true;assert_eq!(l.run(true).1,5000);
    l.loss=100;assert_eq!(l.run(true).0,1500);
    l.loss=0;l.outage=0;l.kbps=10;assert!(l.run(false).0>0);
}
