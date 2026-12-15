// SPDX-License-Identifier: GPL-3.0-or-later
// Included by the pinned Vulkan renderer at its display blit.
static const u32 easu_shader[] = {
#include "easu.inc"
};
static const u32 rcas_shader[] = {
#include "rcas.inc"
};

extern int tantei_fsr_enabled, tantei_fsr_sharpening;
static VkDescriptorSetLayout fsr_set_layout;
static VkPipelineLayout fsr_layout;
static VkPipeline fsr_pipe[2];
static VkSampler fsr_sampler;

typedef struct {
    VkImage image;
    VmaAllocation allocation;
    VkImageView view;
} FsrImage;

typedef struct {
    u32 iw, ih, ow, oh;
    int srgb;
    FsrImage input, scaled, output;
    VkDescriptorPool pool;
    VkDescriptorSet sets[2];
} FsrTargets;
static FsrTargets* fsr_targets;

static VkPipeline fsr_pipeline(const u32* code, size_t words) {
    VkShaderModule shader = vk_module_spv(code, words);
    if (!shader) return VK_NULL_HANDLE;
    VkComputePipelineCreateInfo ci = {.sType = VK_STRUCTURE_TYPE_COMPUTE_PIPELINE_CREATE_INFO,
        .stage = {.sType = VK_STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_CREATE_INFO,
                  .stage = VK_SHADER_STAGE_COMPUTE_BIT, .module = shader, .pName = "main"},
        .layout = fsr_layout};
    VkPipeline pipe = VK_NULL_HANDLE;
    VK_OK(vkCreateComputePipelines(g_vk.dev, VK_NULL_HANDLE, 1, &ci, NULL, &pipe));
    vkDestroyShaderModule(g_vk.dev, shader, NULL);
    return pipe;
}

static int fsr_init(void) {
    static int attempted;
    if (attempted) return fsr_pipe[1] != VK_NULL_HANDLE;
    attempted = 1;
    VkSamplerCreateInfo sampler = {.sType = VK_STRUCTURE_TYPE_SAMPLER_CREATE_INFO,
        .magFilter = VK_FILTER_LINEAR, .minFilter = VK_FILTER_LINEAR,
        .addressModeU = VK_SAMPLER_ADDRESS_MODE_CLAMP_TO_EDGE,
        .addressModeV = VK_SAMPLER_ADDRESS_MODE_CLAMP_TO_EDGE,
        .addressModeW = VK_SAMPLER_ADDRESS_MODE_CLAMP_TO_EDGE};
    if (!VK_OK(vkCreateSampler(g_vk.dev, &sampler, NULL, &fsr_sampler))) return 0;
    VkDescriptorSetLayoutBinding bindings[] = {
        {0, VK_DESCRIPTOR_TYPE_COMBINED_IMAGE_SAMPLER, 1, VK_SHADER_STAGE_COMPUTE_BIT, NULL},
        {1, VK_DESCRIPTOR_TYPE_STORAGE_IMAGE, 1, VK_SHADER_STAGE_COMPUTE_BIT, NULL}};
    VkDescriptorSetLayoutCreateInfo ds = {.sType = VK_STRUCTURE_TYPE_DESCRIPTOR_SET_LAYOUT_CREATE_INFO,
        .bindingCount = 2, .pBindings = bindings};
    if (!VK_OK(vkCreateDescriptorSetLayout(g_vk.dev, &ds, NULL, &fsr_set_layout))) return 0;
    VkPushConstantRange push = {VK_SHADER_STAGE_COMPUTE_BIT, 0, 8};
    VkPipelineLayoutCreateInfo layout = {.sType = VK_STRUCTURE_TYPE_PIPELINE_LAYOUT_CREATE_INFO,
        .setLayoutCount = 1, .pSetLayouts = &fsr_set_layout, .pushConstantRangeCount = 1,
        .pPushConstantRanges = &push};
    if (!VK_OK(vkCreatePipelineLayout(g_vk.dev, &layout, NULL, &fsr_layout))) return 0;
    fsr_pipe[0] = fsr_pipeline(easu_shader, sizeof easu_shader / sizeof(u32));
    if (fsr_pipe[0]) fsr_pipe[1] = fsr_pipeline(rcas_shader, sizeof rcas_shader / sizeof(u32));
    return fsr_pipe[1] != VK_NULL_HANDLE;
}

static int fsr_image(FsrImage* target, VkFormat format, VkFormat view_format, u32 w, u32 h,
                     VkImageUsageFlags usage) {
    VkImageCreateInfo image = {.sType = VK_STRUCTURE_TYPE_IMAGE_CREATE_INFO,
        .flags = format != view_format ? VK_IMAGE_CREATE_MUTABLE_FORMAT_BIT : 0,
        .imageType = VK_IMAGE_TYPE_2D, .format = format, .extent = {w, h, 1}, .mipLevels = 1,
        .arrayLayers = 1, .samples = VK_SAMPLE_COUNT_1_BIT, .usage = usage};
    VmaAllocationCreateInfo alloc = {.usage = VMA_MEMORY_USAGE_AUTO_PREFER_DEVICE};
    if (!VK_OK(vmaCreateImage(g_vk.vma, &image, &alloc, &target->image, &target->allocation, NULL))) return 0;
    VkImageViewCreateInfo view = {.sType = VK_STRUCTURE_TYPE_IMAGE_VIEW_CREATE_INFO,
        .image = target->image, .viewType = VK_IMAGE_VIEW_TYPE_2D, .format = view_format,
        .subresourceRange = {VK_IMAGE_ASPECT_COLOR_BIT, 0, 1, 0, 1}};
    return VK_OK(vkCreateImageView(g_vk.dev, &view, NULL, &target->view));
}

static void fsr_free_targets(void* ptr) {
    FsrTargets* t = ptr;
    vkDestroyDescriptorPool(g_vk.dev, t->pool, NULL);
    FsrImage* images[] = {&t->input, &t->scaled, &t->output};
    for (int i = 0; i < 3; ++i) {
        vkDestroyImageView(g_vk.dev, images[i]->view, NULL);
        if (images[i]->image) vmaDestroyImage(g_vk.vma, images[i]->image, images[i]->allocation);
    }
    free(t);
}

static FsrTargets* fsr_resize(u32 iw, u32 ih, u32 ow, u32 oh, int srgb) {
    FsrTargets* t = fsr_targets;
    if (t && t->iw == iw && t->ih == ih && t->ow == ow && t->oh == oh && t->srgb == srgb) return t;
    if (t) vk_defer_call(fsr_free_targets, t); // Earlier presents can still reference its sets.
    fsr_targets = NULL;
    t = calloc(1, sizeof *t);
    if (!t) return NULL;
    t->iw = iw; t->ih = ih; t->ow = ow; t->oh = oh; t->srgb = srgb;
    VkFormat unorm = VK_FORMAT_R8G8B8A8_UNORM, fp16 = VK_FORMAT_R16G16B16A16_SFLOAT;
    if (!fsr_image(&t->input, srgb ? VK_FORMAT_R8G8B8A8_SRGB : unorm, unorm, iw, ih,
                   VK_IMAGE_USAGE_TRANSFER_DST_BIT | VK_IMAGE_USAGE_SAMPLED_BIT) ||
        !fsr_image(&t->scaled, fp16, fp16, ow, oh, VK_IMAGE_USAGE_STORAGE_BIT | VK_IMAGE_USAGE_SAMPLED_BIT) ||
        !fsr_image(&t->output, fp16, fp16, ow, oh, VK_IMAGE_USAGE_STORAGE_BIT | VK_IMAGE_USAGE_TRANSFER_SRC_BIT))
        goto fail;
    VkDescriptorPoolSize sizes[] = {{VK_DESCRIPTOR_TYPE_COMBINED_IMAGE_SAMPLER, 2}, {VK_DESCRIPTOR_TYPE_STORAGE_IMAGE, 2}};
    VkDescriptorPoolCreateInfo pool = {.sType = VK_STRUCTURE_TYPE_DESCRIPTOR_POOL_CREATE_INFO,
        .maxSets = 2, .poolSizeCount = 2, .pPoolSizes = sizes};
    if (!VK_OK(vkCreateDescriptorPool(g_vk.dev, &pool, NULL, &t->pool))) goto fail;
    VkDescriptorSetLayout layouts[] = {fsr_set_layout, fsr_set_layout};
    VkDescriptorSetAllocateInfo sets = {.sType = VK_STRUCTURE_TYPE_DESCRIPTOR_SET_ALLOCATE_INFO,
        .descriptorPool = t->pool, .descriptorSetCount = 2, .pSetLayouts = layouts};
    if (!VK_OK(vkAllocateDescriptorSets(g_vk.dev, &sets, t->sets))) goto fail;
    VkImageView views[] = {t->input.view, t->scaled.view, t->output.view};
    for (int i = 0; i < 2; ++i) {
        VkDescriptorImageInfo read = {fsr_sampler, views[i], VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL};
        VkDescriptorImageInfo write = {VK_NULL_HANDLE, views[i+1], VK_IMAGE_LAYOUT_GENERAL};
        VkWriteDescriptorSet writes[] = {
            {.sType = VK_STRUCTURE_TYPE_WRITE_DESCRIPTOR_SET, .dstSet = t->sets[i], .dstBinding = 0,
             .descriptorCount = 1, .descriptorType = VK_DESCRIPTOR_TYPE_COMBINED_IMAGE_SAMPLER, .pImageInfo = &read},
            {.sType = VK_STRUCTURE_TYPE_WRITE_DESCRIPTOR_SET, .dstSet = t->sets[i], .dstBinding = 1,
             .descriptorCount = 1, .descriptorType = VK_DESCRIPTOR_TYPE_STORAGE_IMAGE, .pImageInfo = &write}};
        vkUpdateDescriptorSets(g_vk.dev, 2, writes, 0, NULL);
    }
    LOG("Tantei: Vulkan FSR 1 (EASU + RCAS) %ux%u -> %ux%u, sharpening %d\n",
        iw, ih, ow, oh, __atomic_load_n(&tantei_fsr_sharpening, __ATOMIC_RELAXED));
    return fsr_targets = t;
fail:
    fsr_free_targets(t);
    return NULL;
}

static int fsr_present(VkCommandBuffer cb, Surf* src, VkImage dst, const VkImageBlit* region,
                       u32 iw, u32 ih, u32 ow, u32 oh, int srgb) {
    if (!__atomic_load_n(&tantei_fsr_enabled, __ATOMIC_RELAXED) || !iw || !ih || ow < iw || oh < ih) return 0;
    if (!fsr_init()) return 0;
    FsrTargets* t = fsr_resize(iw, ih, ow, oh, srgb);
    if (!t) return 0;
    const VkImageAspectFlags color = VK_IMAGE_ASPECT_COLOR_BIT;
    const VkPipelineStageFlags2 blit = VK_PIPELINE_STAGE_2_BLIT_BIT, compute = VK_PIPELINE_STAGE_2_COMPUTE_SHADER_BIT;
    const VkImageLayout from = VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL, to = VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL;
    const VkImageLayout sampled = VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL, storage = VK_IMAGE_LAYOUT_GENERAL;
    // The original blit includes the guest crop and flip. Copy those pixels 1:1 before reconstruction.
    VkImageBlit copy = *region;
    copy.dstOffsets[0] = (VkOffset3D){0, 0, 0};
    copy.dstOffsets[1] = (VkOffset3D){(i32)iw, (i32)ih, 1};
    vk_barrier(cb, t->input.image, color, compute, 0, VK_IMAGE_LAYOUT_UNDEFINED, blit, VK_ACCESS_2_TRANSFER_WRITE_BIT, to);
    rec_CmdBlitImage(cb, src->img, from, t->input.image, to, 1, &copy, VK_FILTER_NEAREST);
    vk_barrier(cb, t->input.image, color, blit, VK_ACCESS_2_TRANSFER_WRITE_BIT, to, compute, VK_ACCESS_2_SHADER_SAMPLED_READ_BIT, sampled);

    int sharpening = __atomic_load_n(&tantei_fsr_sharpening, __ATOMIC_RELAXED);
    struct { float stops; u32 srgb; } options = {sharpening / 100.0f, (u32)srgb};
    rec_CmdPushConstants(cb, fsr_layout, VK_SHADER_STAGE_COMPUTE_BIT, 0, sizeof options, &options);
    for (int i = 0; i < 2; ++i) {
        VkImage image = i ? t->output.image : t->scaled.image;
        vk_barrier(cb, image, color, i ? blit : compute, 0, VK_IMAGE_LAYOUT_UNDEFINED,
                   compute, VK_ACCESS_2_SHADER_STORAGE_WRITE_BIT, storage);
        rec_CmdBindPipeline(cb, VK_PIPELINE_BIND_POINT_COMPUTE, fsr_pipe[i]);
        rec_CmdBindDescriptorSets(cb, VK_PIPELINE_BIND_POINT_COMPUTE, fsr_layout, 0, 1, &t->sets[i], 0, NULL);
        rec_CmdDispatch(cb, (ow + 7) / 8, (oh + 7) / 8, 1);
        vk_barrier(cb, image, color, compute, VK_ACCESS_2_SHADER_STORAGE_WRITE_BIT, storage, i ? blit : compute,
                   i ? VK_ACCESS_2_TRANSFER_READ_BIT : VK_ACCESS_2_SHADER_SAMPLED_READ_BIT, i ? from : sampled);
    }
    copy = *region;
    copy.srcOffsets[0] = (VkOffset3D){0, 0, 0};
    copy.srcOffsets[1] = (VkOffset3D){(i32)ow, (i32)oh, 1};
    rec_CmdBlitImage(cb, t->output.image, from, dst, to, 1, &copy, VK_FILTER_NEAREST);
    return 1;
}
