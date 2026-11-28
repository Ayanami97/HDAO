//! Optional wisland-inspired motion for Daozai's existing Rust renderer.
//!
//! Spring tuning and glass-light direction reference MomoCyann/wisland
//! 87b00a033d2df667b113fcd8addecacd6bf67e74 (MIT), ui/island.py and ui/shape.py.
//! Daozai keeps its native window, content layout, input regions and renderers;
//! this is a bounded adaptation, not a Python/PySide6 engine embedding.

use eframe::egui::{self,Color32,Pos2,Rect};

pub(crate) const EXPAND:(f32,f32)=(420.0,0.62);
pub(crate) const COLLAPSE:(f32,f32)=(460.0,0.64);
pub(crate) const FOLLOW:(f32,f32)=(900.0,0.78);
pub(crate) const SNAP:(f32,f32)=(300.0,0.38);
pub(crate) const HOVER_SECONDS:f64=0.22;
pub(crate) const LEAVE_SECONDS:f64=0.45;

/// The upstream teardrop deformation saturates at 2600 px/s. Daozai keeps
/// rectangular native blur/hit bounds, so the same speed response drives its
/// existing along-edge stretch rather than introducing a mismatched silhouette.
pub(crate) fn stretch(speed:f32)->f32 {
    if !speed.is_finite(){return 0.0;}
    (speed.abs()/2600.0).min(1.0)*0.22
}

/// A bounded impact at docking/centering, replacing penetration through the
/// screen edge with aspect squash as wisland does for a negative snap gap.
pub(crate) fn impact_scale(impact:f32)->(f32,f32) {
    let impact=if impact.is_finite(){impact.clamp(-0.3,1.0)}else{0.0};
    (1.0+impact*0.10,1.0-impact*0.13)
}

fn edge_mesh(rect:Rect,radius:f32,light:bool)->egui::Mesh {
    let mut mesh=egui::Mesh::default();
    if rect.width()<4.0||rect.height()<4.0{return mesh;}
    let rect=rect.shrink(0.5);
    let radius=radius.min(rect.width().min(rect.height())*0.5).max(1.0);
    let inner=rect.shrink(1.0);
    let inner_radius=(radius-1.0).max(0.0);
    let corners=[
        (Pos2::new(rect.right()-radius,rect.top()+radius),-std::f32::consts::FRAC_PI_2),
        (Pos2::new(rect.right()-radius,rect.bottom()-radius),0.0),
        (Pos2::new(rect.left()+radius,rect.bottom()-radius),std::f32::consts::FRAC_PI_2),
        (Pos2::new(rect.left()+radius,rect.top()+radius),std::f32::consts::PI),
    ];
    const STEPS:usize=12;
    for (center,start) in corners {
        for step in 0..=STEPS {
            let angle=start+std::f32::consts::FRAC_PI_2*step as f32/STEPS as f32;
            let direction=egui::vec2(angle.cos(),angle.sin());
            let point=center+direction*radius;
            let inside=center+direction*inner_radius;
            let vertical=((point.y-rect.top())/rect.height()).clamp(0.0,1.0);
            // Upstream glass has white 26/14 at the top, zero at the middle,
            // and 10 at the bottom. Confine that cue to the rim here so text
            // contrast continues to be controlled by Daozai's glass_tint.
            let sheen=if vertical<0.5 {(if light{26.0}else{14.0})*(1.0-vertical*2.0)}else{10.0*(vertical*2.0-1.0)};
            let alpha=((if light{48.0}else{24.0})+sheen*3.0).round() as u8;
            for pos in [point,inside.clamp(inner.min,inner.max)] {
                mesh.vertices.push(egui::epaint::Vertex{pos,uv:egui::epaint::WHITE_UV,color:Color32::from_white_alpha(alpha)});
            }
        }
    }
    let count=mesh.vertices.len()/2;
    for index in 0..count {
        let next=(index+1)%count;
        let (a,b,c,d)=(index as u32*2,index as u32*2+1,next as u32*2,next as u32*2+1);
        mesh.indices.extend_from_slice(&[a,c,b,b,c,d]);
    }
    mesh
}

pub(crate) fn paint_glass_edge(painter:&egui::Painter,rect:Rect,radius:f32,light:bool) {
    painter.add(egui::Shape::mesh(edge_mesh(rect,radius,light)));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::anim::Spring;

    fn sample(hz:u32)->(f32,f32) {
        let mut spring=Spring::new(0.0,EXPAND.0,EXPAND.1);spring.target=1.0;
        let mut peak=0.0f32;
        for _ in 0..hz*2 {spring.step(1.0/hz as f32);peak=peak.max(spring.pos);}
        assert!(spring.settled(1.0));(peak,spring.pos)
    }
    #[test]
    fn wisland_expand_is_bouncy_but_settles_at_different_refresh_rates() {
        let (slow,_)=sample(30);let (fast,_)=sample(144);
        assert!(slow>1.06&&slow<1.10,"overshoot {slow}");
        assert!((slow-fast).abs()<0.015);
    }
    #[test]
    fn docking_impact_remains_inside_safe_aspect_limits() {
        let mut impact=Spring::new(0.0,SNAP.0,SNAP.1);impact.vel=12.0;
        let mut peak=0.0f32;
        for _ in 0..240 {
            impact.step(1.0/120.0);peak=peak.max(impact.pos);
            let (along,across)=impact_scale(impact.pos);
            assert!((0.97..=1.10).contains(&along));assert!((0.87..=1.04).contains(&across));
        }
        assert!(peak>0.2);assert!(impact.settled(1.0));
        assert_eq!(impact_scale(f32::NAN),(1.0,1.0));
        assert_eq!(stretch(f32::INFINITY),0.0);assert_eq!(stretch(2600.0),0.22);
    }
    #[test]
    fn glass_rim_stays_inside_native_shape_bounds() {
        let rect=Rect::from_min_max(egui::pos2(12.0,6.0),egui::pos2(431.0,146.0));
        for light in [true,false] {
            let mesh=edge_mesh(rect,26.0,light);
            assert!(!mesh.indices.is_empty());
            assert!(mesh.vertices.iter().all(|v|rect.contains(v.pos)&&v.color.a()<=126));
            assert!(mesh.indices.iter().all(|i|(*i as usize)<mesh.vertices.len()));
        }
    }
}
